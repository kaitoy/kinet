import {
  AlertCircle,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Clock,
  Eye,
  Info,
  Mail,
  OctagonAlert,
  RefreshCw,
  RotateCcw,
  Save,
  Send,
  Trash2,
  type LucideIcon,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { useAuth } from '@/auth/AuthContext';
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
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import {
  DataTable,
  type DataTableColumnDef,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { WorkspaceViewHeader, useDelayedPending } from '@/shared/DesignPrimitives';
import { getErrorMessage } from '@/shared/api';
import {
  NOTIFICATION_TYPE_LABELS,
  formatNotificationFullTimestamp,
  formatNotificationRelativeTime,
  formatNotificationTypeLabel,
} from '@/shared/notifications/format';
import {
  NOTIFICATION_TYPES,
  type NotificationOutboxRecord,
  type OutboxStatus,
  type SmtpSecurity,
  type SmtpSettingsResponse,
  type UpdateSmtpSettingsRequest,
} from '@/shared/types';
import {
  deleteAdminOutboxItem,
  listAdminOutbox,
  retryAdminOutboxItem,
  sendAdminSmtpTestEmail,
  getAdminSmtpSettings,
  updateAdminSmtpSettings,
} from '../notificationsAdminApi';

/** Props for {@link NotificationsAdminView}. */
export interface NotificationsAdminViewProps {
  /** Optional callback returning to the active ticket queue. */
  onBack?: () => void;
}

const OUTBOX_PAGE_SIZE = 20;
const DEFAULT_SMTP_PORT = 587;
const DEFAULT_OUTBOX_SORT: DataTableSort = {
  field: 'created_at',
  direction: 'desc',
};

const SMTP_SECURITY_OPTIONS: ReadonlyArray<{ value: SmtpSecurity; label: string }> = [
  { value: 'starttls', label: 'STARTTLS' },
  { value: 'ssl', label: 'SSL/TLS' },
  { value: 'none', label: 'None' },
];

const OUTBOX_STATUS_META: Record<
  OutboxStatus,
  { label: string; Icon: LucideIcon; className: string }
> = {
  failed: {
    label: 'Failed',
    Icon: OctagonAlert,
    className:
      'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
  },
  pending: {
    label: 'Pending',
    Icon: Clock,
    className:
      'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
  },
  sending: {
    label: 'Sending',
    Icon: RefreshCw,
    className:
      'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
  },
  sent: {
    label: 'Sent',
    Icon: CheckCircle2,
    className:
      'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
  },
};

const STATUS_FILTER_ORDER: ReadonlyArray<{ key: 'all' | OutboxStatus; label: string }> = [
  { key: 'all', label: 'All' },
  { key: 'failed', label: 'Failed' },
  { key: 'pending', label: 'Pending' },
  { key: 'sending', label: 'Sending' },
  { key: 'sent', label: 'Sent' },
];

interface SmtpDraft {
  enabled: boolean;
  host: string;
  port: string;
  security: SmtpSecurity;
  username: string;
  password: string;
  clearPassword: boolean;
  fromEmail: string;
  fromName: string;
}

interface OutboxCounts {
  pending_count: number;
  sending_count: number;
  sent_count: number;
  failed_count: number;
}

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

function draftFromSmtpSettings(settings: SmtpSettingsResponse): SmtpDraft {
  return {
    enabled: settings.enabled,
    host: settings.host ?? '',
    port: String(settings.port ?? DEFAULT_SMTP_PORT),
    security: settings.security,
    username: settings.username ?? '',
    password: '',
    clearPassword: false,
    fromEmail: settings.from_email ?? '',
    fromName: settings.from_name ?? '',
  };
}

function formatSortParam(sort: DataTableSort | null): string | undefined {
  if (!sort) {
    return undefined;
  }
  return sort.direction === 'desc' ? `-${sort.field}` : sort.field;
}

function buildOutboxFilters(
  statusFilter: 'all' | OutboxStatus,
  columnFilters: DataTableFilterValues,
): string[] {
  const expressions: string[] = [];
  if (statusFilter !== 'all') {
    expressions.push(`status:eq:${statusFilter}`);
  }
  const recipient = typeof columnFilters.recipient === 'string' ? columnFilters.recipient.trim() : '';
  if (recipient) {
    expressions.push(`recipient:like:${recipient}`);
  }
  const notificationType =
    typeof columnFilters.notification_type === 'string'
      ? columnFilters.notification_type.trim()
      : '';
  if (notificationType) {
    expressions.push(`notification_type:eq:${notificationType}`);
  }
  return expressions;
}

function readPayloadString(payload: Record<string, unknown>, key: string): string | null {
  const value = payload[key];
  return typeof value === 'string' && value.length > 0 ? value : null;
}

function readPayloadReferences(payload: Record<string, unknown>): string[] {
  const value = payload.references;
  if (!Array.isArray(value)) {
    return [];
  }
  return value.filter((item): item is string => typeof item === 'string' && item.length > 0);
}

function OutboxStatusBadge({ status }: { status: OutboxStatus }) {
  const { label, Icon, className } = OUTBOX_STATUS_META[status];
  return (
    <Badge
      variant="outline"
      className={cn(
        'gap-1 font-mono text-[0.71875rem] leading-[1.3913] tabular-nums forced-colors:border-[CanvasText]',
        className,
      )}
    >
      <Icon
        className={cn('size-3 shrink-0', status === 'sending' && 'motion-safe:animate-spin')}
        aria-hidden="true"
        focusable="false"
      />
      <span>{label}</span>
    </Badge>
  );
}

/**
 * Admin-only Operator Workbench view for configuring outbound SMTP email delivery,
 * sending self-addressed test emails, and inspecting, retrying, or deleting entries
 * in the notification delivery outbox queue.
 */
export function NotificationsAdminView({ onBack }: NotificationsAdminViewProps) {
  const { user } = useAuth();
  const idPrefix = useId();
  const mountedRef = useRef(true);

  const [activeTab, setActiveTab] = useState<'smtp' | 'outbox'>('smtp');

  // SMTP Settings state
  const [settings, setSettings] = useState<SmtpSettingsResponse | null>(null);
  const [draft, setDraft] = useState<SmtpDraft | null>(null);
  const [smtpLoading, setSmtpLoading] = useState(true);
  const [smtpLoadError, setSmtpLoadError] = useState<string | null>(null);
  const [smtpError, setSmtpError] = useState<string | null>(null);
  const [smtpStatus, setSmtpStatus] = useState<string | null>(null);
  const [savingSmtp, setSavingSmtp] = useState(false);
  const [testingSmtp, setTestingSmtp] = useState(false);
  const [smtpReloadTick, setSmtpReloadTick] = useState(0);
  const showSmtpLoading = useDelayedPending(smtpLoading && !draft);
  const smtpAbortRef = useRef<AbortController | null>(null);

  // Delivery Queue state
  const [statusFilter, setStatusFilter] = useState<'all' | OutboxStatus>('all');
  const [columnFilters, setColumnFilters] = useState<DataTableFilterValues>({});
  const [sort, setSort] = useState<DataTableSort | null>(DEFAULT_OUTBOX_SORT);
  const [offset, setOffset] = useState(0);
  const [outboxReloadTick, setOutboxReloadTick] = useState(0);

  const [rows, setRows] = useState<NotificationOutboxRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [counts, setCounts] = useState<OutboxCounts | null>(null);
  const [outboxLoading, setOutboxLoading] = useState(false);
  const [outboxError, setOutboxError] = useState<string | null>(null);
  const [outboxStatus, setOutboxStatus] = useState<string | null>(null);
  const [retryingId, setRetryingId] = useState<string | null>(null);
  const [inspectTarget, setInspectTarget] = useState<NotificationOutboxRecord | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<NotificationOutboxRecord | null>(null);
  const [deleting, setDeleting] = useState(false);
  const showOutboxLoading = useDelayedPending(outboxLoading && rows.length === 0);

  const outboxAbortRef = useRef<AbortController | null>(null);
  const outboxSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      smtpAbortRef.current?.abort();
      outboxAbortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    smtpAbortRef.current?.abort();
    const controller = new AbortController();
    smtpAbortRef.current = controller;

    setSmtpLoading(true);
    setSmtpLoadError(null);

    void getAdminSmtpSettings(controller.signal)
      .then((data) => {
        if (controller.signal.aborted || !mountedRef.current) {
          return;
        }
        setSettings(data);
        setDraft(draftFromSmtpSettings(data));
      })
      .catch((err) => {
        if (controller.signal.aborted || !mountedRef.current || isAbortError(err)) {
          return;
        }
        setSmtpLoadError(getErrorMessage(err, 'Failed to load SMTP settings.'));
      })
      .finally(() => {
        if (!controller.signal.aborted && mountedRef.current) {
          setSmtpLoading(false);
        }
      });
  }, [smtpReloadTick]);

  useEffect(() => {
    if (activeTab !== 'outbox') {
      return;
    }

    outboxAbortRef.current?.abort();
    const controller = new AbortController();
    outboxAbortRef.current = controller;
    const seq = ++outboxSeqRef.current;

    setOutboxLoading(true);
    setOutboxError(null);

    const filters = buildOutboxFilters(statusFilter, columnFilters);
    void listAdminOutbox({
      limit: OUTBOX_PAGE_SIZE,
      offset,
      sort: formatSortParam(sort),
      filters: filters.length > 0 ? filters : undefined,
      signal: controller.signal,
    })
      .then((data) => {
        if (controller.signal.aborted || !mountedRef.current || seq !== outboxSeqRef.current) {
          return;
        }
        if (data.items.length === 0 && offset > 0 && data.total > 0) {
          const clampedOffset = Math.max(
            0,
            Math.floor((data.total - 1) / OUTBOX_PAGE_SIZE) * OUTBOX_PAGE_SIZE,
          );
          if (clampedOffset !== offset) {
            setOffset(clampedOffset);
            return;
          }
        }
        setRows(data.items);
        setTotal(data.total);
        setCounts({
          pending_count: data.pending_count,
          sending_count: data.sending_count,
          sent_count: data.sent_count,
          failed_count: data.failed_count,
        });
      })
      .catch((err) => {
        if (
          controller.signal.aborted ||
          !mountedRef.current ||
          seq !== outboxSeqRef.current ||
          isAbortError(err)
        ) {
          return;
        }
        setOutboxError(getErrorMessage(err, 'Failed to load delivery queue.'));
      })
      .finally(() => {
        if (!controller.signal.aborted && mountedRef.current && seq === outboxSeqRef.current) {
          setOutboxLoading(false);
        }
      });
  }, [activeTab, statusFilter, columnFilters, sort, offset, outboxReloadTick]);

  const handleSaveSmtp = useCallback(
    async (event: FormEvent<HTMLFormElement>) => {
      event.preventDefault();
      if (!draft || savingSmtp || testingSmtp) {
        return;
      }

      const trimmedPort = draft.port.trim();
      const parsedPort = Number(trimmedPort);
      if (
        !trimmedPort ||
        !Number.isInteger(parsedPort) ||
        parsedPort < 1 ||
        parsedPort > 65535
      ) {
        setSmtpStatus(null);
        setSmtpError('SMTP port must be a whole number between 1 and 65535.');
        return;
      }

      const payload: UpdateSmtpSettingsRequest = {
        enabled: draft.enabled,
        host: draft.host.trim() || null,
        port: parsedPort,
        security: draft.security,
        username: draft.username.trim() || null,
        from_email: draft.fromEmail.trim() || null,
        from_name: draft.fromName.trim() || null,
      };
      if (draft.clearPassword) {
        payload.password = null;
      } else if (draft.password.length > 0) {
        payload.password = draft.password;
      }

      setSavingSmtp(true);
      setSmtpError(null);
      setSmtpStatus(null);

      try {
        const updated = await updateAdminSmtpSettings(payload);
        if (!mountedRef.current) {
          return;
        }
        setSettings(updated);
        setDraft(draftFromSmtpSettings(updated));
        setSmtpStatus('SMTP settings saved.');
      } catch (err) {
        if (!mountedRef.current) {
          return;
        }
        setSmtpError(getErrorMessage(err, 'Failed to save SMTP settings.'));
      } finally {
        if (mountedRef.current) {
          setSavingSmtp(false);
        }
      }
    },
    [draft, savingSmtp, testingSmtp],
  );

  const handleSendTestEmail = useCallback(async () => {
    if (!settings?.enabled || savingSmtp || testingSmtp) {
      return;
    }
    setTestingSmtp(true);
    setSmtpError(null);
    setSmtpStatus(null);
    try {
      const result = await sendAdminSmtpTestEmail();
      if (!mountedRef.current) {
        return;
      }
      setSmtpStatus(`Test email sent to ${result.sent_to}.`);
    } catch (err) {
      if (!mountedRef.current) {
        return;
      }
      setSmtpError(getErrorMessage(err, 'Failed to send test email.'));
    } finally {
      if (mountedRef.current) {
        setTestingSmtp(false);
      }
    }
  }, [savingSmtp, settings?.enabled, testingSmtp]);

  const handleStatusFilterChange = useCallback((next: 'all' | OutboxStatus) => {
    setStatusFilter(next);
    setOffset(0);
  }, []);

  const handleSortChange = useCallback((nextSort: DataTableSort | null) => {
    setSort(nextSort);
    setOffset(0);
  }, []);

  const handleColumnFilterChange = useCallback(
    (filterKey: string, value: string | string[] | undefined) => {
      setColumnFilters((prev) => {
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

  const handleRetryOutbox = useCallback(async (record: NotificationOutboxRecord) => {
    setRetryingId(record.id);
    setOutboxError(null);
    setOutboxStatus(null);
    try {
      await retryAdminOutboxItem(record.id);
      if (!mountedRef.current) {
        return;
      }
      setOutboxStatus(`Queued retry for ${record.recipient}.`);
      setOutboxReloadTick((tick) => tick + 1);
    } catch (err) {
      if (!mountedRef.current) {
        return;
      }
      setOutboxError(getErrorMessage(err, 'Failed to retry delivery.'));
    } finally {
      if (mountedRef.current) {
        setRetryingId(null);
      }
    }
  }, []);

  const handleConfirmDelete = useCallback(async () => {
    const target = deleteTarget;
    if (!target || deleting) {
      return;
    }
    const shouldStepBack = offset > 0 && rows.length === 1;
    setDeleting(true);
    setOutboxError(null);
    setOutboxStatus(null);
    try {
      await deleteAdminOutboxItem(target.id);
      if (!mountedRef.current) {
        return;
      }
      setDeleteTarget(null);
      setOutboxStatus(`Deleted delivery record for ${target.recipient}.`);
      if (shouldStepBack) {
        setOffset(Math.max(0, offset - OUTBOX_PAGE_SIZE));
      } else {
        setOutboxReloadTick((tick) => tick + 1);
      }
    } catch (err) {
      if (!mountedRef.current) {
        return;
      }
      setDeleteTarget(null);
      setOutboxError(getErrorMessage(err, 'Failed to delete delivery record.'));
    } finally {
      if (mountedRef.current) {
        setDeleting(false);
      }
    }
  }, [deleteTarget, deleting, offset, rows.length]);

  const typeFilterOptions = useMemo(
    () =>
      NOTIFICATION_TYPES.map((type) => ({
        value: type,
        label: NOTIFICATION_TYPE_LABELS[type],
      })),
    [],
  );

  const columns = useMemo<DataTableColumnDef<NotificationOutboxRecord>[]>(
    () => [
      {
        id: 'status',
        header: 'Status',
        visibility: 'always',
        noTruncate: true,
        sortKey: 'status',
        cell: (row) => <OutboxStatusBadge status={row.status} />,
      },
      {
        id: 'notification_type',
        header: 'Event Type',
        noTruncate: true,
        sortKey: 'notification_type',
        filter: {
          kind: 'select',
          options: typeFilterOptions,
          allLabel: 'All events',
        },
        cell: (row) => (
          <span className="text-[0.8125rem] text-foreground">
            {formatNotificationTypeLabel(row.notification_type)}
          </span>
        ),
      },
      {
        id: 'recipient',
        header: 'Recipient',
        sortKey: 'recipient',
        filter: { kind: 'text', placeholder: 'Filter recipient...' },
        className: 'font-mono text-[0.8125rem]',
        cell: (row) => row.recipient,
      },
      {
        id: 'subject',
        header: 'Subject',
        cell: (row) => row.subject || '—',
      },
      {
        id: 'attempts',
        header: 'Attempts',
        noTruncate: true,
        sortKey: 'attempts',
        className: 'font-mono text-xs tabular-nums text-[var(--color-ink-secondary)]',
        cell: (row) => `${row.attempts} / ${row.max_attempts}`,
      },
      {
        id: 'timestamp',
        header: 'Created / Sent',
        noTruncate: true,
        sortKey: 'created_at',
        cell: (row) => {
          const ts = row.sent_at ?? row.created_at;
          const prefix = row.sent_at ? 'Sent ' : '';
          return (
            <time
              dateTime={ts}
              title={formatNotificationFullTimestamp(ts)}
              className="font-mono text-xs text-muted-foreground tabular-nums"
            >
              {prefix}
              {formatNotificationRelativeTime(ts)}
            </time>
          );
        },
      },
      {
        id: 'actions',
        header: 'Actions',
        visibility: 'always',
        noTruncate: true,
        cell: (row) => (
          <div className="flex items-center gap-1.5">
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setInspectTarget(row)}
            >
              <Eye className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Inspect</span>
            </Button>
            {row.status === 'failed' && (
              <Button
                type="button"
                variant="outline"
                size="compact"
                disabled={retryingId === row.id}
                onClick={() => void handleRetryOutbox(row)}
              >
                <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>{retryingId === row.id ? 'Retrying...' : 'Retry'}</span>
              </Button>
            )}
            {(row.status === 'sent' || row.status === 'failed') && (
              <Button
                type="button"
                variant="outline"
                size="compact"
                className="border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)]"
                onClick={() => setDeleteTarget(row)}
              >
                <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Delete</span>
              </Button>
            )}
          </div>
        ),
      },
    ],
    [handleRetryOutbox, retryingId, typeFilterOptions],
  );

  const countForFilter = (key: 'all' | OutboxStatus): number | null => {
    if (!counts) {
      return null;
    }
    switch (key) {
      case 'all':
        return (
          counts.pending_count +
          counts.sending_count +
          counts.sent_count +
          counts.failed_count
        );
      case 'failed':
        return counts.failed_count;
      case 'pending':
        return counts.pending_count;
      case 'sending':
        return counts.sending_count;
      case 'sent':
        return counts.sent_count;
    }
  };

  const startNum = rows.length === 0 ? 0 : offset + 1;
  const endNum = rows.length === 0 ? 0 : Math.min(total, offset + rows.length);
  const hasPrev = offset > 0;
  const hasNext = offset + OUTBOX_PAGE_SIZE < total;

  const inspectMessageId = inspectTarget ? readPayloadString(inspectTarget.payload, 'message_id') : null;
  const inspectInReplyTo = inspectTarget ? readPayloadString(inspectTarget.payload, 'in_reply_to') : null;
  const inspectReferences = inspectTarget ? readPayloadReferences(inspectTarget.payload) : [];
  const inspectDeepLink = inspectTarget ? readPayloadString(inspectTarget.payload, 'deep_link') : null;
  const inspectBody = inspectTarget ? readPayloadString(inspectTarget.payload, 'body') : null;
  const hasThreadingHeaders = Boolean(
    inspectMessageId || inspectInReplyTo || inspectReferences.length > 0 || inspectDeepLink,
  );

  return (
    <section
      className="flex min-w-0 flex-col gap-3.5"
      aria-label="Notifications & Integrations"
    >
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="Notifications & Integrations"
          onBack={onBack}
        />
      </Card>

      <Tabs
        value={activeTab}
        onValueChange={(value) => setActiveTab(value as 'smtp' | 'outbox')}
        className="flex flex-col gap-3.5"
      >
        <TabsList aria-label="Notification administration sections">
          <TabsTrigger value="smtp">
            <Mail className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>SMTP Settings</span>
          </TabsTrigger>
          <TabsTrigger value="outbox">
            <Send className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>Delivery Queue</span>
          </TabsTrigger>
        </TabsList>

        <TabsContent value="smtp" className="flex flex-col gap-3.5">
          {smtpStatus && (
            <Alert
              role="status"
              aria-live="polite"
              className="items-center border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
            >
              <CheckCircle2 aria-hidden="true" focusable="false" />
              <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
                <span>{smtpStatus}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() => setSmtpStatus(null)}
                >
                  Dismiss
                </Button>
              </AlertDescription>
            </Alert>
          )}

          {smtpError && (
            <Alert variant="destructive" className="items-center">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{smtpError}</AlertDescription>
            </Alert>
          )}

          {smtpLoadError && !draft ? (
            <Alert variant="destructive" className="items-center">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
                <span>{smtpLoadError}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() => setSmtpReloadTick((tick) => tick + 1)}
                >
                  <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Retry</span>
                </Button>
              </AlertDescription>
            </Alert>
          ) : showSmtpLoading || !draft || !settings ? (
            <Card className="gap-4 p-5" aria-busy="true" aria-label="Loading SMTP settings">
              <Skeleton className="h-6 w-48" />
              <Skeleton className="h-10 w-full" />
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Skeleton className="h-10 w-full" />
                <Skeleton className="h-10 w-full" />
              </div>
              <Skeleton className="h-10 w-full" />
            </Card>
          ) : (
            <Card className="gap-5 py-5">
              <CardHeader className="gap-1 px-5 py-0">
                <CardTitle className="text-base font-semibold text-foreground">
                  Outbound SMTP Relay
                </CardTitle>
                <CardDescription>
                  Configure the SMTP server used for outbound ticket notification emails.
                </CardDescription>
              </CardHeader>

              <CardContent className="flex flex-col gap-5 px-5 py-0">
                {!settings.app_base_url_configured && (
                  <Alert
                    role="note"
                    className="border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)] [&>svg]:text-[var(--color-info-fg)] *:data-[slot=alert-description]:text-[var(--color-info-fg)]"
                  >
                    <Info aria-hidden="true" focusable="false" />
                    <AlertDescription>
                      Notification emails will omit direct ticket deep links until{' '}
                      <code className="rounded-[var(--radius-xs)] border border-[var(--color-info-border)] bg-card/60 px-1 py-px font-mono text-xs">
                        APP_BASE_URL
                      </code>{' '}
                      is configured on the server.
                    </AlertDescription>
                  </Alert>
                )}

                <form
                  aria-label="SMTP settings"
                  className="flex flex-col gap-5"
                  onSubmit={(event) => void handleSaveSmtp(event)}
                >
                  <div className="flex items-center justify-between gap-4 rounded-[var(--radius-control)] border border-border bg-[var(--color-surface-subtle)] px-4 py-3">
                    <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <Label htmlFor={`${idPrefix}-smtp-enabled`} className="cursor-pointer font-semibold">
                        Enable email notifications
                      </Label>
                      <p className="text-xs text-muted-foreground">
                        When disabled, no new outbound email deliveries are queued or sent.
                      </p>
                    </div>
                    <Switch
                      id={`${idPrefix}-smtp-enabled`}
                      checked={draft.enabled}
                      onCheckedChange={(checked) =>
                        setDraft((prev) => (prev ? { ...prev, enabled: checked } : prev))
                      }
                    />
                  </div>

                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                    <div className="flex flex-col gap-1.5 sm:col-span-2">
                      <Label htmlFor={`${idPrefix}-smtp-host`}>SMTP Host</Label>
                      <Input
                        id={`${idPrefix}-smtp-host`}
                        type="text"
                        placeholder="smtp.example.com"
                        autoComplete="off"
                        value={draft.host}
                        onChange={(event) =>
                          setDraft((prev) =>
                            prev ? { ...prev, host: event.target.value } : prev,
                          )
                        }
                      />
                    </div>

                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-smtp-port`}>SMTP Port</Label>
                      <Input
                        id={`${idPrefix}-smtp-port`}
                        type="number"
                        min={1}
                        max={65535}
                        step={1}
                        className="tabular-nums"
                        value={draft.port}
                        onChange={(event) =>
                          setDraft((prev) =>
                            prev ? { ...prev, port: event.target.value } : prev,
                          )
                        }
                      />
                    </div>
                  </div>

                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-smtp-security`}>Security</Label>
                      <Select
                        value={draft.security}
                        onValueChange={(value) =>
                          setDraft((prev) =>
                            prev ? { ...prev, security: value as SmtpSecurity } : prev,
                          )
                        }
                      >
                        <SelectTrigger id={`${idPrefix}-smtp-security`} className="w-full">
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                          {SMTP_SECURITY_OPTIONS.map((option) => (
                            <SelectItem key={option.value} value={option.value}>
                              {option.label}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    </div>

                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-smtp-username`}>SMTP Username</Label>
                      <Input
                        id={`${idPrefix}-smtp-username`}
                        type="text"
                        autoComplete="off"
                        value={draft.username}
                        onChange={(event) =>
                          setDraft((prev) =>
                            prev ? { ...prev, username: event.target.value } : prev,
                          )
                        }
                      />
                    </div>
                  </div>

                  <div className="flex flex-col gap-2">
                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-smtp-password`}>SMTP Password</Label>
                      <Input
                        id={`${idPrefix}-smtp-password`}
                        type="password"
                        autoComplete="new-password"
                        placeholder={settings.password_set ? 'Saved' : ''}
                        disabled={draft.clearPassword}
                        value={draft.password}
                        onChange={(event) =>
                          setDraft((prev) =>
                            prev ? { ...prev, password: event.target.value } : prev,
                          )
                        }
                      />
                    </div>

                    {settings.password_set && (
                      <div className="flex items-center gap-2">
                        <Checkbox
                          id={`${idPrefix}-smtp-clear-password`}
                          checked={draft.clearPassword}
                          onCheckedChange={(checked) => {
                            const shouldClear = checked === true;
                            setDraft((prev) =>
                              prev
                                ? {
                                    ...prev,
                                    clearPassword: shouldClear,
                                    password: shouldClear ? '' : prev.password,
                                  }
                                : prev,
                            );
                          }}
                        />
                        <Label
                          htmlFor={`${idPrefix}-smtp-clear-password`}
                          className="cursor-pointer text-xs font-normal text-muted-foreground"
                        >
                          Clear saved password
                        </Label>
                      </div>
                    )}
                  </div>

                  <Separator />

                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-smtp-from-email`}>From Address</Label>
                      <Input
                        id={`${idPrefix}-smtp-from-email`}
                        type="email"
                        placeholder="kinet@example.com"
                        value={draft.fromEmail}
                        onChange={(event) =>
                          setDraft((prev) =>
                            prev ? { ...prev, fromEmail: event.target.value } : prev,
                          )
                        }
                      />
                    </div>

                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-smtp-from-name`}>From Name</Label>
                      <Input
                        id={`${idPrefix}-smtp-from-name`}
                        type="text"
                        placeholder="kinet"
                        value={draft.fromName}
                        onChange={(event) =>
                          setDraft((prev) =>
                            prev ? { ...prev, fromName: event.target.value } : prev,
                          )
                        }
                      />
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        type="submit"
                        disabled={savingSmtp || testingSmtp}
                        className="min-w-32"
                      >
                        <Save className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>{savingSmtp ? 'Saving...' : 'Save Settings'}</span>
                      </Button>

                      <Button
                        type="button"
                        variant="outline"
                        disabled={!settings.enabled || savingSmtp || testingSmtp}
                        onClick={() => void handleSendTestEmail()}
                        className="min-w-36"
                      >
                        <Send className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>{testingSmtp ? 'Sending...' : 'Send Test Email'}</span>
                      </Button>
                    </div>

                    <p className="text-xs text-muted-foreground">
                      Test email uses saved settings and sends to{' '}
                      <span className="font-mono text-foreground">
                        {user?.email ?? 'your signed-in email address'}
                      </span>
                      .
                    </p>
                  </div>
                </form>
              </CardContent>
            </Card>
          )}
        </TabsContent>

        <TabsContent value="outbox" className="flex flex-col gap-3.5">
          <Card className="gap-3 p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div
                className="flex flex-wrap items-center gap-1.5"
                role="group"
                aria-label="Filter by delivery status"
              >
                {STATUS_FILTER_ORDER.map((item) => {
                  const active = statusFilter === item.key;
                  const count = countForFilter(item.key);
                  return (
                    <Button
                      key={item.key}
                      type="button"
                      variant={active ? 'secondary' : 'outline'}
                      size="compact"
                      aria-pressed={active}
                      onClick={() => handleStatusFilterChange(item.key)}
                      className={cn(
                        active &&
                          'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
                      )}
                    >
                      <span>{item.label}</span>
                      <Badge
                        variant="secondary"
                        className={cn(
                          'h-auto min-w-5 justify-center border-transparent px-1.5 py-px font-mono text-[0.6875rem] leading-[1.3] font-semibold tabular-nums',
                          active
                            ? 'bg-card text-[var(--color-on-accent-soft)]'
                            : 'bg-muted text-muted-foreground',
                        )}
                      >
                        {count === null ? '—' : count}
                      </Badge>
                    </Button>
                  );
                })}
              </div>

              <Button
                type="button"
                variant="outline"
                size="compact"
                disabled={outboxLoading}
                onClick={() => setOutboxReloadTick((tick) => tick + 1)}
              >
                <RefreshCw
                  className={cn(
                    'size-3.5 shrink-0',
                    outboxLoading && 'motion-safe:animate-spin',
                  )}
                  aria-hidden="true"
                  focusable="false"
                />
                <span>Refresh</span>
              </Button>
            </div>
          </Card>

          {outboxStatus && (
            <Alert
              role="status"
              aria-live="polite"
              className="items-center border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
            >
              <CheckCircle2 aria-hidden="true" focusable="false" />
              <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
                <span>{outboxStatus}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() => setOutboxStatus(null)}
                >
                  Dismiss
                </Button>
              </AlertDescription>
            </Alert>
          )}

          {outboxError && (
            <Alert variant="destructive" className="items-center">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
                <span>{outboxError}</span>
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  onClick={() => setOutboxReloadTick((tick) => tick + 1)}
                >
                  <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Refresh</span>
                </Button>
              </AlertDescription>
            </Alert>
          )}

          <Card className="flex min-w-0 flex-col gap-0 overflow-hidden py-0">
            <DataTable
              columns={columns}
              rows={rows}
              caption="Delivery queue"
              getRowKey={(row) => row.id}
              loading={showOutboxLoading}
              loadingLabel="Loading delivery queue"
              emptyMessage="No outbound deliveries match the current filters."
              sort={sort}
              onSortChange={handleSortChange}
              filters={columnFilters}
              onFilterChange={handleColumnFilterChange}
              containerClassName="min-h-48 max-h-[min(65dvh,42rem)]"
            />

            {(rows.length > 0 || total > 0) && (
              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border px-3.5 py-2.5 font-mono text-xs text-muted-foreground tabular-nums">
                <span>
                  Showing {startNum}–{endNum} of {total}
                </span>
                <div className="inline-flex items-center gap-1.5">
                  <Button
                    type="button"
                    variant="outline"
                    size="compact"
                    disabled={!hasPrev || outboxLoading}
                    onClick={() => setOffset(Math.max(0, offset - OUTBOX_PAGE_SIZE))}
                  >
                    <ChevronLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>Previous</span>
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="compact"
                    disabled={!hasNext || outboxLoading}
                    onClick={() => setOffset(offset + OUTBOX_PAGE_SIZE)}
                  >
                    <span>Next</span>
                    <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  </Button>
                </div>
              </div>
            )}
          </Card>
        </TabsContent>
      </Tabs>

      <Dialog
        open={inspectTarget !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) {
            setInspectTarget(null);
          }
        }}
      >
        <DialogContent className="max-h-[85dvh] overflow-y-auto sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>Delivery Record Details</DialogTitle>
            <DialogDescription>
              {inspectTarget
                ? `${formatNotificationTypeLabel(inspectTarget.notification_type)} to ${inspectTarget.recipient}`
                : 'Inspect outbound notification metadata and body.'}
            </DialogDescription>
          </DialogHeader>

          {inspectTarget && (
            <div className="flex flex-col gap-4">
              {inspectTarget.last_error && (
                <Alert variant="destructive">
                  <AlertCircle aria-hidden="true" focusable="false" />
                  <AlertDescription className="break-words font-mono text-xs">
                    {inspectTarget.last_error}
                  </AlertDescription>
                </Alert>
              )}

              <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
                <div className="sm:col-span-2">
                  <dt className="text-xs font-semibold text-muted-foreground">ID</dt>
                  <dd className="mt-0.5 break-all font-mono text-xs text-foreground">
                    {inspectTarget.id}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs font-semibold text-muted-foreground">Channel</dt>
                  <dd className="mt-0.5 font-mono text-xs text-foreground">
                    {inspectTarget.channel}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs font-semibold text-muted-foreground">Status</dt>
                  <dd className="mt-1">
                    <OutboxStatusBadge status={inspectTarget.status} />
                  </dd>
                </div>
                <div>
                  <dt className="text-xs font-semibold text-muted-foreground">Notification Type</dt>
                  <dd className="mt-0.5 text-foreground">
                    {formatNotificationTypeLabel(inspectTarget.notification_type)}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs font-semibold text-muted-foreground">Attempts</dt>
                  <dd className="mt-0.5 font-mono text-xs text-foreground tabular-nums">
                    {inspectTarget.attempts} / {inspectTarget.max_attempts}
                  </dd>
                </div>
                <div className="sm:col-span-2">
                  <dt className="text-xs font-semibold text-muted-foreground">Recipient</dt>
                  <dd className="mt-0.5 break-all font-mono text-xs text-foreground">
                    {inspectTarget.recipient}
                  </dd>
                </div>
                <div className="sm:col-span-2">
                  <dt className="text-xs font-semibold text-muted-foreground">Subject</dt>
                  <dd className="mt-0.5 break-words text-foreground">
                    {inspectTarget.subject || '—'}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs font-semibold text-muted-foreground">Created</dt>
                  <dd className="mt-0.5 font-mono text-xs text-foreground tabular-nums">
                    {formatNotificationFullTimestamp(inspectTarget.created_at)}
                  </dd>
                </div>
                <div>
                  <dt className="text-xs font-semibold text-muted-foreground">Next Attempt</dt>
                  <dd className="mt-0.5 font-mono text-xs text-foreground tabular-nums">
                    {formatNotificationFullTimestamp(inspectTarget.next_attempt_at)}
                  </dd>
                </div>
                {inspectTarget.sent_at && (
                  <div className="sm:col-span-2">
                    <dt className="text-xs font-semibold text-muted-foreground">Sent</dt>
                    <dd className="mt-0.5 font-mono text-xs text-foreground tabular-nums">
                      {formatNotificationFullTimestamp(inspectTarget.sent_at)}
                    </dd>
                  </div>
                )}
              </dl>

              {hasThreadingHeaders && (
                <>
                  <Separator />
                  <div className="flex flex-col gap-2">
                    <h3 className="text-xs font-semibold text-muted-foreground uppercase tracking-[0.04em]">
                      Headers &amp; Links
                    </h3>
                    <dl className="grid grid-cols-1 gap-2 text-xs">
                      {inspectMessageId && (
                        <div>
                          <dt className="font-semibold text-muted-foreground">Message-ID</dt>
                          <dd className="mt-0.5 break-all font-mono text-foreground">
                            {inspectMessageId}
                          </dd>
                        </div>
                      )}
                      {inspectInReplyTo && (
                        <div>
                          <dt className="font-semibold text-muted-foreground">In-Reply-To</dt>
                          <dd className="mt-0.5 break-all font-mono text-foreground">
                            {inspectInReplyTo}
                          </dd>
                        </div>
                      )}
                      {inspectReferences.length > 0 && (
                        <div>
                          <dt className="font-semibold text-muted-foreground">References</dt>
                          <dd className="mt-0.5 break-all font-mono text-foreground">
                            {inspectReferences.join(' ')}
                          </dd>
                        </div>
                      )}
                      {inspectDeepLink && (
                        <div>
                          <dt className="font-semibold text-muted-foreground">Deep Link</dt>
                          <dd className="mt-0.5 break-all font-mono text-foreground">
                            {inspectDeepLink}
                          </dd>
                        </div>
                      )}
                    </dl>
                  </div>
                </>
              )}

              <Separator />

              <div className="flex flex-col gap-1.5">
                <h3 className="text-xs font-semibold text-muted-foreground uppercase tracking-[0.04em]">
                  Message Body
                </h3>
                <pre className="max-h-72 overflow-auto rounded-[var(--radius-control)] border border-border bg-[var(--color-surface-recessed)] p-3 font-mono text-xs break-words whitespace-pre-wrap text-foreground">
                  {inspectBody ?? 'No body stored.'}
                </pre>
              </div>
            </div>
          )}
        </DialogContent>
      </Dialog>

      <AlertDialog
        open={deleteTarget !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && !deleting) {
            setDeleteTarget(null);
          }
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete delivery record?</AlertDialogTitle>
            <AlertDialogDescription>
              The delivery record for{' '}
              <span className="font-mono text-foreground">{deleteTarget?.recipient}</span>
              {deleteTarget?.subject ? ` ("${deleteTarget.subject}")` : ''} will be permanently
              deleted. This action cannot be undone.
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
