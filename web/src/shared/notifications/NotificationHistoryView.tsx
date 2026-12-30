import {
  AlertCircle,
  ArrowLeft,
  Check,
  CheckCheck,
  ChevronLeft,
  ChevronRight,
  Mail,
  RefreshCw,
  Trash2,
} from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button, buttonVariants } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { ColumnPicker } from '@/components/ui/column-picker';
import {
  BOOL_FILTER_OPTIONS,
  DataTable,
  boolCell,
  type DataTableColumnDef,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import { useColumnVisibility } from '@/lib/useColumnVisibility';
import { cn } from '@/lib/utils';
import { useDelayedPending } from '@/shared/DesignPrimitives';
import { getErrorMessage } from '@/shared/api';
import type { NotificationRecord, NotificationType } from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { useNotifications } from './NotificationsContext';
import { listNotifications } from './api';
import {
  NOTIFICATION_TYPE_LABELS,
  formatNotificationRelativeTime,
  formatNotificationTypeLabel,
} from './format';

/** Props for {@link NotificationHistoryView}. */
export interface NotificationHistoryViewProps {
  /** Workspace key used to namespace persisted column visibility (`'ops'` or `'portal'`). */
  workspaceKey: 'ops' | 'portal';
  /** Notification types offered in the Type column filter for the active workspace role. */
  allowedTypes: readonly NotificationType[];
  /** Label rendered on the Back button (e.g., `"Back to Tickets"`). */
  backLabel: string;
  /** Called when the user clicks the Back button. */
  onBack: () => void;
  /** Called when the user clicks a notification row's title to navigate to its ticket. */
  onOpenTicket: (notification: NotificationRecord) => void;
  /** Optional callback invoked when the user clicks the Email Preferences button. */
  onOpenPreferences?: () => void;
}

const PAGE_SIZE = 20;

const DEFAULT_SORT: DataTableSort = {
  field: 'created_at',
  direction: 'desc',
};

const NOTIFICATION_TYPE_BADGE_CLASSES: Record<NotificationType, string> = {
  ticket_created:
    'border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)]',
  ticket_assigned:
    'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
  ticket_group_assigned:
    'border-[var(--color-problem-border)] bg-[var(--color-problem-bg)] text-[var(--color-problem-fg)]',
  ticket_status_changed:
    'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
  public_comment_added:
    'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
  internal_comment_added:
    'border-[var(--color-internal-border)] bg-[var(--color-internal-surface)] text-[var(--color-ink)]',
  priority_escalated:
    'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
  approval_requested:
    'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
  approval_decided:
    'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
};

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

function formatSortParam(sort: DataTableSort | null): string | undefined {
  if (!sort) {
    return undefined;
  }
  return sort.direction === 'desc' ? `-${sort.field}` : sort.field;
}

function buildFilterExpressions(filters: DataTableFilterValues): string[] {
  const expressions: string[] = [];
  const titleVal = typeof filters.title === 'string' ? filters.title.trim() : '';
  if (titleVal) {
    expressions.push(`title:like:${titleVal}`);
  }
  const typeVal =
    typeof filters.notification_type === 'string' ? filters.notification_type.trim() : '';
  if (typeVal) {
    expressions.push(`notification_type:eq:${typeVal}`);
  }
  const readVal = typeof filters.read === 'string' ? filters.read.trim() : '';
  if (readVal === 'true' || readVal === 'false') {
    expressions.push(`read:eq:${readVal}`);
  }
  return expressions;
}

/**
 * Full-page server-backed notification history table supporting sorting, column filtering,
 * pagination, column visibility persistence, per-row/bulk read actions, and confirmed deletion.
 */
export function NotificationHistoryView({
  workspaceKey,
  allowedTypes,
  backLabel,
  onBack,
  onOpenTicket,
  onOpenPreferences,
}: NotificationHistoryViewProps): JSX.Element {
  const { unreadCount, mutationVersion, refresh, markRead, markAllRead, removeNotification } =
    useNotifications();

  const [offset, setOffset] = useState(0);
  const [sort, setSort] = useState<DataTableSort | null>(DEFAULT_SORT);
  const [filters, setFilters] = useState<DataTableFilterValues>({});
  const [reloadTick, setReloadTick] = useState(0);

  const [rows, setRows] = useState<NotificationRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [confirmTarget, setConfirmTarget] = useState<NotificationRecord | null>(null);
  const [deleting, setDeleting] = useState(false);

  const showLoading = useDelayedPending(loading && rows.length === 0);

  const abortRef = useRef<AbortController | null>(null);
  const requestSeqRef = useRef(0);
  const ignoredSelfMutationsRef = useRef(0);
  const lastSeenMutationVersionRef = useRef(mutationVersion);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      abortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    const delta = mutationVersion - lastSeenMutationVersionRef.current;
    if (delta <= 0) {
      return;
    }
    lastSeenMutationVersionRef.current = mutationVersion;
    if (ignoredSelfMutationsRef.current >= delta) {
      ignoredSelfMutationsRef.current -= delta;
      return;
    }
    ignoredSelfMutationsRef.current = 0;
    setReloadTick((tick) => tick + 1);
  }, [mutationVersion]);

  useEffect(() => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const requestSeq = ++requestSeqRef.current;

    setLoading(true);
    setError(null);

    const filterExpressions = buildFilterExpressions(filters);
    void listNotifications(
      {
        limit: PAGE_SIZE,
        offset,
        sort: formatSortParam(sort),
        filters: filterExpressions.length > 0 ? filterExpressions : undefined,
      },
      controller.signal,
    )
      .then((data) => {
        if (controller.signal.aborted || requestSeq !== requestSeqRef.current) {
          return;
        }
        // Defensive clamp if another session or bulk action emptied the current page.
        if (data.items.length === 0 && offset > 0) {
          const clampedOffset =
            data.total > 0 ? Math.max(0, Math.floor((data.total - 1) / PAGE_SIZE) * PAGE_SIZE) : 0;
          if (clampedOffset !== offset) {
            setOffset(clampedOffset);
            return;
          }
        }
        setRows(data.items);
        setTotal(data.total);
      })
      .catch((err) => {
        if (
          controller.signal.aborted ||
          requestSeq !== requestSeqRef.current ||
          isAbortError(err)
        ) {
          return;
        }
        setError(getErrorMessage(err, 'Failed to load notifications.'));
      })
      .finally(() => {
        if (!controller.signal.aborted && requestSeq === requestSeqRef.current) {
          setLoading(false);
        }
      });
  }, [offset, sort, filters, reloadTick]);

  const handleSortChange = useCallback((nextSort: DataTableSort | null) => {
    setSort(nextSort);
    setOffset(0);
  }, []);

  const handleFilterChange = useCallback(
    (filterKey: string, value: string | string[] | undefined) => {
      setFilters((prev) => {
        const next = { ...prev };
        const hasValue = Array.isArray(value)
          ? value.length > 0
          : typeof value === 'string' && value.length > 0;
        if (hasValue && value !== undefined) {
          next[filterKey] = value;
        } else {
          delete next[filterKey];
        }
        return next;
      });
      setOffset(0);
    },
    [],
  );

  const handleMarkRead = useCallback(
    async (id: string) => {
      ignoredSelfMutationsRef.current += 1;
      setRows((prev) => prev.map((row) => (row.id === id ? { ...row, read: true } : row)));
      try {
        await markRead(id);
      } finally {
        if (mountedRef.current) {
          setReloadTick((tick) => tick + 1);
        }
      }
    },
    [markRead],
  );

  const handleMarkAllRead = useCallback(async () => {
    ignoredSelfMutationsRef.current += 1;
    setRows((prev) => prev.map((row) => (row.read ? row : { ...row, read: true })));
    try {
      await markAllRead();
    } finally {
      if (mountedRef.current) {
        setReloadTick((tick) => tick + 1);
      }
    }
  }, [markAllRead]);

  const handleRefresh = useCallback(() => {
    setReloadTick((tick) => tick + 1);
    void refresh();
  }, [refresh]);

  const handleConfirmDelete = useCallback(async () => {
    const target = confirmTarget;
    if (!target || deleting) {
      return;
    }

    const shouldStepBack = offset > 0 && rows.length === 1;
    const nextOffset = shouldStepBack ? Math.max(0, offset - PAGE_SIZE) : offset;

    setDeleting(true);
    setError(null);
    ignoredSelfMutationsRef.current += 1;
    try {
      await removeNotification(target.id, !target.read);
      if (!mountedRef.current) {
        return;
      }
      setConfirmTarget(null);
      if (shouldStepBack) {
        setOffset(nextOffset);
      } else {
        setReloadTick((tick) => tick + 1);
      }
    } catch (err) {
      if (mountedRef.current) {
        setConfirmTarget(null);
        setError(getErrorMessage(err, 'Failed to delete notification.'));
      }
    } finally {
      if (mountedRef.current) {
        setDeleting(false);
      }
    }
  }, [confirmTarget, deleting, offset, removeNotification, rows.length]);

  const typeFilterOptions = useMemo(
    () =>
      allowedTypes.map((type) => ({
        value: type,
        label: NOTIFICATION_TYPE_LABELS[type],
      })),
    [allowedTypes],
  );

  const allColumns = useMemo<DataTableColumnDef<NotificationRecord>[]>(
    () => [
      {
        id: 'title',
        header: 'Title',
        visibility: 'always',
        noTruncate: true,
        shrinkable: true,
        sortKey: 'title',
        filter: { kind: 'text', placeholder: 'Filter title...' },
        cell: (notification) => (
          <button
            type="button"
            onClick={() => {
              if (!notification.read) {
                void handleMarkRead(notification.id);
              }
              onOpenTicket(notification);
            }}
            className="flex w-full min-w-0 cursor-pointer flex-col items-start rounded-[var(--radius-xs)] text-start transition-colors hover:text-primary focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
          >
            <span
              className={cn(
                'block w-full truncate text-[0.8125rem]',
                !notification.read ? 'font-semibold text-foreground' : 'font-normal text-foreground',
              )}
            >
              {notification.title}
            </span>
            {notification.body && (
              <span className="block w-full truncate text-xs text-muted-foreground">
                {notification.body}
              </span>
            )}
          </button>
        ),
      },
      {
        id: 'notification_type',
        header: 'Type',
        noTruncate: true,
        sortKey: 'notification_type',
        filter: {
          kind: 'select',
          options: typeFilterOptions,
          allLabel: 'All types',
        },
        cell: (notification) => (
          <Badge
            variant="outline"
            className={cn(
              'font-mono text-[0.71875rem] leading-[1.3913]',
              NOTIFICATION_TYPE_BADGE_CLASSES[notification.notification_type],
            )}
          >
            {formatNotificationTypeLabel(notification.notification_type)}
          </Badge>
        ),
      },
      {
        id: 'read',
        header: 'Read',
        sortKey: 'read',
        filter: {
          kind: 'select',
          options: BOOL_FILTER_OPTIONS,
          allLabel: 'All',
        },
        className: 'text-center',
        cell: (notification) => boolCell(notification.read),
      },
      {
        id: 'created_at',
        header: 'Created',
        sortKey: 'created_at',
        cell: (notification) => (
          <time
            dateTime={notification.created_at}
            title={formatTimestamp(notification.created_at)}
            className="font-mono text-xs text-muted-foreground tabular-nums"
          >
            {formatNotificationRelativeTime(notification.created_at)}
          </time>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        visibility: 'always',
        noTruncate: true,
        cell: (notification) => (
          <div className="inline-flex items-center gap-1">
            {!notification.read && (
              <Button
                type="button"
                variant="ghost"
                size="compact"
                aria-label="Mark as read"
                title="Mark as read"
                data-testid="history-mark-read"
                className="size-7 p-0 text-muted-foreground hover:text-foreground"
                onClick={() => void handleMarkRead(notification.id)}
              >
                <Check className="size-3.5" aria-hidden="true" focusable="false" />
              </Button>
            )}
            <Button
              type="button"
              variant="ghost"
              size="compact"
              aria-label="Delete notification"
              title="Delete notification"
              data-testid="history-delete"
              className="size-7 p-0 text-muted-foreground hover:text-destructive"
              onClick={() => setConfirmTarget(notification)}
            >
              <Trash2 className="size-3.5" aria-hidden="true" focusable="false" />
            </Button>
          </div>
        ),
      },
    ],
    [handleMarkRead, onOpenTicket, typeFilterOptions],
  );

  const { visibleColumns, options, selected, setSelected, reset, customized } =
    useColumnVisibility(`${workspaceKey}-notifications`, allColumns);

  const startNum = total === 0 ? 0 : offset + 1;
  const endNum = Math.min(total, offset + rows.length);
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <section className="flex min-w-0 flex-col gap-2.5" aria-label="Notifications">
      <Card className="gap-2 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-base leading-[1.3] font-bold tracking-[-0.01em] text-foreground">
            Notifications
          </h2>

          <div className="flex flex-wrap items-center gap-1.5">
            {unreadCount > 0 && (
              <Button
                type="button"
                variant="outline"
                size="compact"
                className="[@media(pointer:coarse)]:h-[var(--control-height)]"
                onClick={() => void handleMarkAllRead()}
              >
                <CheckCheck className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Mark all read</span>
              </Button>
            )}

            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={loading}
              className="[@media(pointer:coarse)]:h-[var(--control-height)]"
              onClick={handleRefresh}
            >
              <RefreshCw
                className={cn('size-3.5 shrink-0', loading && 'motion-safe:animate-spin')}
                aria-hidden="true"
                focusable="false"
              />
              <span>Refresh</span>
            </Button>

            <ColumnPicker
              options={options}
              value={selected}
              onChange={setSelected}
              onReset={reset}
              customized={customized}
            />

            {onOpenPreferences && (
              <Button
                type="button"
                variant="outline"
                size="compact"
                className="[@media(pointer:coarse)]:h-[var(--control-height)]"
                onClick={onOpenPreferences}
              >
                <Mail className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Email Preferences</span>
              </Button>
            )}

            <Button
              type="button"
              variant="outline"
              size="compact"
              className="[@media(pointer:coarse)]:h-[var(--control-height)]"
              onClick={onBack}
            >
              <ArrowLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>{backLabel}</span>
            </Button>
          </div>
        </div>
      </Card>

      {error && (
        <Alert variant="destructive">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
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
              disabled={!hasPrev || loading}
              onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}
            >
              <ChevronLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Previous</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={!hasNext || loading}
              onClick={() => setOffset(offset + PAGE_SIZE)}
            >
              <span>Next</span>
              <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            </Button>
          </div>
        </div>

        <DataTable
          columns={visibleColumns}
          rows={rows}
          caption="Notification history"
          getRowKey={(notification) => notification.id}
          loading={showLoading}
          loadingLabel="Loading notifications"
          emptyMessage="No notifications found."
          sort={sort}
          onSortChange={handleSortChange}
          filters={filters}
          onFilterChange={handleFilterChange}
          containerClassName="min-h-48 max-h-[65dvh]"
        />
      </Card>

      <AlertDialog
        open={confirmTarget !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && !deleting) {
            setConfirmTarget(null);
          }
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete notification?</AlertDialogTitle>
            <AlertDialogDescription>
              &ldquo;{confirmTarget?.title}&rdquo; will be permanently deleted. This action cannot
              be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel type="button" disabled={deleting}>
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction
              type="button"
              disabled={deleting}
              className={buttonVariants({ variant: 'destructive' })}
              onClick={(event) => {
                event.preventDefault();
                void handleConfirmDelete();
              }}
            >
              {deleting ? 'Deleting...' : 'Delete'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
