import { PowerSyncContext, usePowerSyncOrNull, useStatus } from '@powersync/react';
import {
  PowerSyncDatabase,
  WASQLiteVFS,
  type CommonPowerSyncDatabase,
  type PowerSyncBackendConnector,
} from '@powersync/web';
import {
  CheckCircle2,
  CloudOff,
  Command,
  Loader2,
  Plus,
  RefreshCw,
  type LucideIcon,
} from 'lucide-react';
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import { SessionBanner } from '@/shared/SessionBanner';
import { TenantSwitcher } from '@/shared/TenantSwitcher';
import { getCurrentTenant, getCurrentUser } from '@/shared/api';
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
import { Button } from '@/components/ui/button';
import { TooltipProvider } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import {
  KineticLogoMark,
  useDelayedPending,
} from '@/shared/DesignPrimitives';
import { ProfileView } from '@/shared/ProfileView';
import { UserProfileMenu } from '@/shared/UserProfileMenu';
import { NotificationBell } from '@/shared/notifications/NotificationBell';
import { NotificationHistoryView } from '@/shared/notifications/NotificationHistoryView';
import {
  NotificationsProvider,
  useNotifications,
} from '@/shared/notifications/NotificationsContext';
import { useWorkspaceTheme } from '@/shared/theme';
import { getDetailFields, getStatusOptions } from '@/shared/ticketSchema';
import {
  NOTIFICATION_TYPES,
  TICKET_TYPE_LABELS,
  TICKET_TYPES,
  canOpenWorkbench,
  type CurrentUser,
  type TenantSummary,
  type NotificationRecord,
  type TicketRecord,
  type TicketType,
} from '@/shared/types';
import { TicketSchemaProvider } from './TicketSchemaContext';
import { ArchiveSearchView } from './components/ArchiveSearchView';
import { CommandPalette } from './components/CommandPalette';
import { ConflictToast } from './components/ConflictToast';
import { CreateTicketModal } from './components/CreateTicketModal';
import { DeliveryQueueView } from './components/DeliveryQueueView';
import { FieldCustomizationView } from './components/FieldCustomizationView';
import { TicketDetail } from './components/TicketDetail';
import { TicketList } from './components/TicketList';
import { TicketSidebar, type SidebarTicketView } from './components/TicketSidebar';
import { QueuesView } from './components/QueuesView';
import { UserGroupsView } from './components/UserGroupsView';
import { useSidebarQueues, type SidebarQueueView } from './sidebarQueues';
import { UserManagementView } from './components/UserManagementView';
import {
  LIST_TAB_ID,
  WorkspaceTabs,
  type TabFocusRequest,
  type WorkspaceTabEntry,
} from './components/WorkspaceTabs';
import { KinetPowerSyncConnector } from './sync/connector';
import {
  useActiveTicketCountsByType,
  useActiveTickets,
  useTicketDetail,
  useTicketSchema,
  useTicketSummariesByIds,
  useTicketQueues,
  useUserGroups,
  useUsersDirectory,
  type TicketListFilters,
  type TicketTabSummary,
} from './sync/queries';
import { AppSchema } from './sync/schema';
import {
  hasOpenMenuOverlay,
  hasOpenModalOverlay,
  isEditableKeyboardTarget,
} from './ticketFieldMeta';
import { EditOnly, ReadOnlyProvider, useReadOnly } from './readOnly';

export const LAST_OPERATOR_META_ID = 'last_operator_id';

let opsDatabaseSingleton: PowerSyncDatabase | null = null;
let lifecycleChain: Promise<void> = Promise.resolve();

function enqueueLifecycle<T>(task: () => Promise<T>): Promise<T> {
  const next = lifecycleChain.then(task, task);
  lifecycleChain = next.then(
    () => undefined,
    () => undefined,
  );
  return next;
}

/**
 * Identifies whose data the local database holds. A super admin's copy also depends on the
 * tenant they are browsing.
 */
function localSessionKey(
  user: Pick<CurrentUser, 'id' | 'role'>,
  tenant: TenantSummary | null,
): string {
  return user.role === 'super_admin' ? `${user.id}:${tenant?.id}` : user.id;
}

/**
 * Ensures OPFS local SQLite state and pending `ps_crud` mutations are cleared whenever
 * the session (see {@link localSessionKey}) differs from the last one persisted in `ops_meta`
 * (including across full page reloads where sign-out was skipped), then connects PowerSync.
 */
export async function ensureOperatorDatabaseSession(
  db: CommonPowerSyncDatabase,
  connector: PowerSyncBackendConnector,
  operatorId: string,
  isCancelled?: () => boolean,
): Promise<void> {
  await db.waitForReady();
  if (isCancelled?.()) {
    return;
  }

  const stored = await db.getOptional<{ value: string | null }>(
    'SELECT value FROM ops_meta WHERE id = ?',
    [LAST_OPERATOR_META_ID],
  );
  if (isCancelled?.()) {
    return;
  }

  if (stored?.value && stored.value !== operatorId) {
    await db.disconnectAndClear();
    if (isCancelled?.()) {
      return;
    }
    await db.execute('INSERT INTO ops_meta (id, value) VALUES (?, ?)', [
      LAST_OPERATOR_META_ID,
      operatorId,
    ]);
  } else if (!stored) {
    await db.execute('INSERT INTO ops_meta (id, value) VALUES (?, ?)', [
      LAST_OPERATOR_META_ID,
      operatorId,
    ]);
  } else if (stored.value !== operatorId) {
    await db.execute('UPDATE ops_meta SET value = ? WHERE id = ?', [
      operatorId,
      LAST_OPERATOR_META_ID,
    ]);
  }

  if (isCancelled?.()) {
    return;
  }

  await db.connect(connector);
}

function canUseOpfsWorkers(): boolean {
  return (
    typeof Worker !== 'undefined' &&
    typeof navigator !== 'undefined' &&
    'locks' in navigator &&
    Boolean(navigator.locks)
  );
}

/**
 * Returns the singleton operator PowerSyncDatabase backed by OPFS SQLite in browser workers
 * (falling back to SSR no-op adapter in headless test environments lacking Web Workers/Locks).
 */
export function getOpsDatabase(): PowerSyncDatabase {
  if (!opsDatabaseSingleton) {
    opsDatabaseSingleton = new PowerSyncDatabase({
      schema: AppSchema,
      database: canUseOpfsWorkers()
        ? {
            dbFilename: 'kinet-ops.db',
            vfs: WASQLiteVFS.OPFSCoopSyncVFS,
          }
        : {
            dbFilename: 'kinet-ops.db',
            ssrMode: true,
            disableSSRWarning: true,
          },
    });
  }
  return opsDatabaseSingleton;
}

const OpsConnectorContext = createContext<KinetPowerSyncConnector | null>(null);

export function useOpsConnector(): KinetPowerSyncConnector {
  const connector = useContext(OpsConnectorContext);
  if (!connector) {
    throw new Error('useOpsConnector must be used within OpsApp');
  }
  return connector;
}

type SyncConnectionState = 'connected' | 'syncing' | 'connecting' | 'offline';

const SYNC_STATE_META: Record<
  SyncConnectionState,
  { label: string; Icon: LucideIcon; badgeClass: string; iconClass: string }
> = {
  connected: {
    label: 'Connected',
    Icon: CheckCircle2,
    badgeClass: 'border-border bg-muted text-[var(--color-ink-secondary)]',
    iconClass: 'size-3 shrink-0 text-[var(--color-resolved-fg)]',
  },
  syncing: {
    label: 'Syncing',
    Icon: RefreshCw,
    badgeClass:
      'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
    iconClass: 'size-3 shrink-0 motion-safe:animate-spin',
  },
  connecting: {
    label: 'Connecting',
    Icon: Loader2,
    badgeClass:
      'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
    iconClass: 'size-3 shrink-0 motion-safe:animate-spin',
  },
  offline: {
    label: 'Offline Ready',
    Icon: CloudOff,
    badgeClass: 'border-border bg-muted text-muted-foreground',
    iconClass: 'size-3 shrink-0',
  },
};

function OpsSyncStatusBadge() {
  const status = useStatus();
  const isActivelySyncing = Boolean(status.connected && (status.downloading || status.uploading));
  const showSyncing = useDelayedPending(isActivelySyncing, 200);

  const state: SyncConnectionState = status.connected
    ? showSyncing
      ? 'syncing'
      : 'connected'
    : status.connecting
      ? 'connecting'
      : 'offline';

  const { label, Icon, badgeClass, iconClass } = SYNC_STATE_META[state];

  return (
    <Badge
      variant="outline"
      className={cn(
        'gap-1.5 font-mono text-[0.71875rem] leading-[1.3913] tabular-nums forced-colors:border-[CanvasText]',
        badgeClass,
      )}
      data-sync-state={state}
      data-sync-connected={String(status.connected)}
    >
      <Icon className={iconClass} aria-hidden="true" focusable="false" />
      <span>{label}</span>
    </Badge>
  );
}

/** Props for {@link OpsWorkspaceShell}. */
export interface OpsWorkspaceShellProps {
  onSignOut: () => Promise<void>;
  connector?: KinetPowerSyncConnector;
}

/** Compares list filters, treating unset, empty, and `'all'` values as absent. */
function sameListFilters(a: TicketListFilters, b: TicketListFilters): boolean {
  const normalize = (f: TicketListFilters) =>
    JSON.stringify(
      Object.entries(f)
        .filter(([, v]) => v !== undefined && v !== null && v !== '' && v !== 'all')
        .sort(([x], [y]) => x.localeCompare(y)),
    );
  return normalize(a) === normalize(b);
}

/**
 * Main Operator Workbench layout featuring the left ITSM ticket-type sidebar,
 * system notifications integration, and the tabbed main panel hosting the
 * full-width virtualized Ticket List alongside closable Ticket Detail tabs.
 */
export function OpsWorkspaceShell(props: OpsWorkspaceShellProps) {
  const { user } = useAuth();
  const isSuperAdmin = user?.role === 'super_admin';
  return (
    // Super admins receive no notifications, so there is nothing to poll for.
    <NotificationsProvider userId={isSuperAdmin ? null : (user?.id ?? null)}>
      {/* A super admin browsing a tenant sees what its admins see, but changes nothing. */}
      <ReadOnlyProvider value={isSuperAdmin}>
        <OpsWorkspaceShellContent {...props} />
      </ReadOnlyProvider>
    </NotificationsProvider>
  );
}

const OPS_TICKET_DEEP_LINK_RE = /^\/ops\/tickets\/([^/]+)$/;

function parseOpsTicketDeepLink(pathname: string): string | null {
  const match = OPS_TICKET_DEEP_LINK_RE.exec(pathname);
  if (!match) {
    return null;
  }
  try {
    const decoded = decodeURIComponent(match[1]);
    return decoded.length > 0 ? decoded : null;
  } catch {
    return null;
  }
}

function OpsWorkspaceShellContent({
  onSignOut,
  connector: connectorProp,
}: OpsWorkspaceShellProps) {
  useWorkspaceTheme('ops');

  const { user } = useAuth();
  const db = usePowerSyncOrNull();
  // Signing out and stopping an impersonation clear the local database, unsent changes included.
  const [discarding, setDiscarding] = useState<{ leave: () => Promise<void> } | null>(null);
  const leaveUnlessUnsent = async (leave: () => Promise<void>) => {
    // Not knowing whether there are any is no reason to drop them silently.
    const unsent =
      db !== null &&
      (await db.getUploadQueueStats().then(
        (stats) => stats.count > 0,
        () => true,
      ));
    if (unsent) {
      setDiscarding({ leave });
    } else {
      await leave();
    }
  };
  const status = useStatus();
  const location = useLocation();
  const navigate = useNavigate();
  const { unreadCount } = useNotifications();
  const contextConnector = useContext(OpsConnectorContext);
  const connector = connectorProp ?? contextConnector;
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const mountedRef = useRef(true);
  const notificationNavSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // While a sidebar queue is selected, `filters` holds only the sort and search applied on top of it.
  const [filters, setFilters] = useState<TicketListFilters>({});
  const [highlightedTicketId, setHighlightedTicketId] = useState<string | null>(null);
  const [openTabIds, setOpenTabIds] = useState<string[]>([]);
  const [activeTabId, setActiveTabId] = useState<string>(LIST_TAB_ID);
  const [tabFocusRequest, setTabFocusRequest] = useState<TabFocusRequest | null>(null);
  const [tabSnapshots, setTabSnapshots] = useState<Record<string, TicketTabSummary>>({});
  const [reopenedFallbacks, setReopenedFallbacks] = useState<Record<string, TicketRecord>>({});
  const [pendingSearchFocus, setPendingSearchFocus] = useState(false);
  const [pendingDeepLinkTicketId, setPendingDeepLinkTicketId] = useState<string | null>(() =>
    parseOpsTicketDeepLink(location.pathname),
  );
  const [activeView, setActiveView] = useState<
    | 'tickets'
    | 'archive'
    | 'notifications'
    | 'profile'
    | 'users'
    | 'groups'
    | 'queues'
    | 'fields'
    | 'deliveryQueue'
  >('tickets');
  const [archiveTargetRequest, setArchiveTargetRequest] = useState<{
    ticketId: string;
    seq: number;
  } | null>(null);

  useEffect(() => {
    const deepLinkId = parseOpsTicketDeepLink(location.pathname);
    if (deepLinkId) {
      setPendingDeepLinkTicketId(deepLinkId);
    }
  }, [location.pathname]);

  const navigateToView = useCallback(
    (
      view:
        | 'tickets'
        | 'archive'
        | 'notifications'
        | 'profile'
        | 'users'
        | 'groups'
        | 'queues'
        | 'fields'
        | 'deliveryQueue',
    ) => {
      notificationNavSeqRef.current += 1;
      setPendingDeepLinkTicketId(null);
      if (view !== 'archive') {
        setArchiveTargetRequest(null);
      }
      setActiveView(view);
    },
    [],
  );
  const [queueView, setQueueView] = useState<SidebarQueueView | null>(null);
  const [createModalOpen, setCreateModalOpen] = useState(false);
  const [createInitialType, setCreateInitialType] = useState<TicketType>('incident');
  const [paletteOpen, setPaletteOpen] = useState(false);
  const readOnly = useReadOnly();
  const isAdmin = user?.role === 'admin' || user?.role === 'super_admin';

  const { schema: ticketSchema } = useTicketSchema();
  const { total: totalActiveTickets, countsByType } = useActiveTicketCountsByType();
  const { summariesById } = useTicketSummariesByIds(openTabIds);
  const { users, usersById, operators } = useUsersDirectory();
  const { groups } = useUserGroups();
  const { queues: allQueues } = useTicketQueues();
  const sidebarQueues = useSidebarQueues(user?.id ?? '', groups, allQueues, ticketSchema);
  const activeQueue = sidebarQueues.find((queue) => queue.view === queueView);
  const activeQueueFilters = activeQueue?.filters;
  // Derived live so queue edits and group membership changes apply without reselecting.
  const listFilters = useMemo<TicketListFilters>(
    () =>
      activeQueueFilters
        ? { ...activeQueueFilters, sort: filters.sort, search: filters.search }
        : filters,
    [activeQueueFilters, filters],
  );
  const { tickets, isLoading: listLoading } = useActiveTickets(listFilters, ticketSchema);

  useEffect(() => {
    // The selected queue was deleted, deactivated, or hidden: fall back to All Tickets.
    if (queueView && !activeQueue) {
      setQueueView(null);
    }
  }, [queueView, activeQueue]);

  const handleListFiltersChange = useCallback(
    (next: TicketListFilters) => {
      if (activeQueueFilters) {
        const { sort, search, ...rest } = next;
        if (sameListFilters(rest, activeQueueFilters)) {
          setFilters({ sort, search });
          return;
        }
        // Any other filter change (or Clear) turns the queue into an ordinary filtered list.
        // The list has no Watching column filter, so drop it instead of hiding it there.
        setQueueView(null);
        const { watcherId: _watcherId, ...visible } = next;
        setFilters(visible);
        return;
      }
      setFilters(next);
    },
    [activeQueueFilters],
  );

  const activeDetailTicketId = activeTabId === LIST_TAB_ID ? null : activeTabId;
  const detail = useTicketDetail(activeDetailTicketId);

  const listTicketType =
    listFilters.ticketType && listFilters.ticketType !== 'all' ? listFilters.ticketType : null;
  const selectedSidebarView: SidebarTicketView = activeQueue?.view ?? listTicketType ?? 'all';

  const activeQueueLabel =
    activeQueue?.label ?? (listTicketType ? TICKET_TYPE_LABELS[listTicketType] : 'All Tickets');

  useEffect(() => {
    const syncedTicket = detail.ticket;
    if (!syncedTicket) {
      return;
    }
    setReopenedFallbacks((prev) => {
      if (!(syncedTicket.id in prev)) {
        return prev;
      }
      const next = { ...prev };
      delete next[syncedTicket.id];
      return next;
    });
  }, [detail.ticket]);

  useEffect(() => {
    if (tickets.length === 0) {
      if (highlightedTicketId !== null) {
        setHighlightedTicketId(null);
      }
      return;
    }
    if (!highlightedTicketId || !tickets.some((ticket) => ticket.id === highlightedTicketId)) {
      setHighlightedTicketId(tickets[0].id);
    }
  }, [highlightedTicketId, tickets]);

  useEffect(() => {
    if (!pendingSearchFocus || activeView !== 'tickets' || activeTabId !== LIST_TAB_ID) {
      return;
    }
    searchInputRef.current?.focus();
    setPendingSearchFocus(false);
  }, [activeTabId, activeView, pendingSearchFocus]);

  const openTicketTab = useCallback(
    (ticketId: string, snapshot?: TicketTabSummary | TicketRecord) => {
      const resolvedSnapshot =
        snapshot ??
        tickets.find((ticket) => ticket.id === ticketId) ??
        (detail.ticket?.id === ticketId ? detail.ticket : undefined);

      if (resolvedSnapshot) {
        setTabSnapshots((prev) => ({
          ...prev,
          [ticketId]: {
            id: resolvedSnapshot.id,
            ticket_key: resolvedSnapshot.ticket_key,
            ticket_type: resolvedSnapshot.ticket_type,
            title: resolvedSnapshot.title,
            status: resolvedSnapshot.status,
            priority: resolvedSnapshot.priority,
          },
        }));
      }

      notificationNavSeqRef.current += 1;
      setArchiveTargetRequest(null);
      setActiveView('tickets');
      setHighlightedTicketId(ticketId);
      setOpenTabIds((prev) => (prev.includes(ticketId) ? prev : [...prev, ticketId]));
      setActiveTabId(ticketId);
    },
    [detail.ticket, tickets],
  );

  const handleOpenNotificationTicket = useCallback(
    async (notification: NotificationRecord) => {
      const requestSeq = ++notificationNavSeqRef.current;

      const localTicket = tickets.find((t) => t.id === notification.ticket_id);
      if (localTicket) {
        openTicketTab(localTicket.id, localTicket);
        return;
      }

      let foundInDb = false;
      if (db && typeof db.getOptional === 'function') {
        try {
          const row = await db.getOptional<{ id: string }>(
            'SELECT id FROM tickets WHERE id = ?',
            [notification.ticket_id],
          );
          foundInDb = Boolean(row?.id);
        } catch {
          foundInDb = false;
        }
      }

      if (!mountedRef.current || requestSeq !== notificationNavSeqRef.current) {
        return;
      }

      if (foundInDb) {
        openTicketTab(notification.ticket_id);
        return;
      }

      setArchiveTargetRequest((prev) => ({
        ticketId: notification.ticket_id,
        seq: (prev?.seq ?? 0) + 1,
      }));
      setActiveView('archive');
    },
    [db, openTicketTab, tickets],
  );

  useEffect(() => {
    if (!pendingDeepLinkTicketId) {
      return;
    }

    let cancelled = false;
    const targetId = pendingDeepLinkTicketId;

    const localMatch = tickets.find((ticket) => ticket.id === targetId);
    if (localMatch) {
      setPendingDeepLinkTicketId(null);
      openTicketTab(localMatch.id, localMatch);
      navigate('/ops', { replace: true });
      return;
    }

    const resolveDeepLink = async () => {
      let foundInDb = false;
      if (db && typeof db.getOptional === 'function') {
        try {
          const row = await db.getOptional<{ id: string }>(
            'SELECT id FROM tickets WHERE id = ?',
            [targetId],
          );
          foundInDb = Boolean(row?.id);
        } catch {
          foundInDb = false;
        }
      }

      if (cancelled || !mountedRef.current) {
        return;
      }

      if (foundInDb) {
        setPendingDeepLinkTicketId(null);
        openTicketTab(targetId);
        navigate('/ops', { replace: true });
        return;
      }

      if (status.hasSynced) {
        notificationNavSeqRef.current += 1;
        setPendingDeepLinkTicketId(null);
        setArchiveTargetRequest((prev) => ({
          ticketId: targetId,
          seq: (prev?.seq ?? 0) + 1,
        }));
        setActiveView('archive');
        navigate('/ops', { replace: true });
      }
    };

    void resolveDeepLink();

    return () => {
      cancelled = true;
    };
  }, [db, navigate, openTicketTab, pendingDeepLinkTicketId, status.hasSynced, tickets]);

  const closeTicketTab = useCallback(
    (ticketId: string, options?: { focusAdjacent?: boolean }) => {
      const closedIndex = openTabIds.indexOf(ticketId);
      if (closedIndex < 0) {
        return;
      }
      const nextOpenTabIds = openTabIds.filter((id) => id !== ticketId);
      setOpenTabIds(nextOpenTabIds);

      if (activeTabId === ticketId) {
        const nextActiveId =
          nextOpenTabIds[closedIndex] ?? nextOpenTabIds[closedIndex - 1] ?? LIST_TAB_ID;
        setActiveTabId(nextActiveId);
        if (options?.focusAdjacent) {
          setTabFocusRequest((prev) => ({
            tabId: nextActiveId,
            seq: (prev?.seq ?? 0) + 1,
          }));
        }
      }

      setTabSnapshots((prev) => {
        if (!(ticketId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[ticketId];
        return next;
      });
      setReopenedFallbacks((prev) => {
        if (!(ticketId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[ticketId];
        return next;
      });
    },
    [activeTabId, openTabIds],
  );

  const handleSelectSidebarView = useCallback(
    (view: SidebarTicketView) => {
      navigateToView('tickets');
      setActiveTabId(LIST_TAB_ID);
      const queue = sidebarQueues.find((q) => q.view === view);
      if (queue) {
        setQueueView(queue.view);
        setFilters({});
        return;
      }
      const ticketType = TICKET_TYPES.find((type) => type === view);
      setQueueView(null);
      setFilters((prev) => {
        if (!ticketType) {
          return { ...prev, ticketType: 'all' };
        }
        const validStatuses = getStatusOptions(ticketSchema, ticketType).map((o) => o.option_key);
        const nextStatus =
          prev.status && prev.status !== 'all' && !validStatuses.includes(prev.status)
            ? 'all'
            : prev.status;
        const validDetailKeys = new Set(
          getDetailFields(ticketSchema, ticketType).map((field) => field.field_key),
        );
        let nextCustomFilters = prev.customFilters;
        if (prev.customFilters) {
          const keptEntries = Object.entries(prev.customFilters).filter(([key]) =>
            validDetailKeys.has(key),
          );
          nextCustomFilters =
            keptEntries.length > 0 ? Object.fromEntries(keptEntries) : undefined;
        }
        const nextSort =
          prev.sort?.field.startsWith('detail:') &&
          !validDetailKeys.has(prev.sort.field.slice('detail:'.length))
            ? null
            : prev.sort?.field === 'ticket_type'
              ? null
              : prev.sort;
        return {
          ...prev,
          ticketType,
          status: nextStatus,
          customFilters: nextCustomFilters,
          sort: nextSort,
        };
      });
    },
    [navigateToView, sidebarQueues, ticketSchema],
  );

  const defaultCreateType: TicketType = listTicketType ?? 'incident';

  useEffect(() => {
    function handleWorkspaceShortcut(event: KeyboardEvent) {
      if (createModalOpen || paletteOpen || activeView !== 'tickets') {
        return;
      }
      if (
        hasOpenModalOverlay() ||
        hasOpenMenuOverlay() ||
        isEditableKeyboardTarget(event.target)
      ) {
        return;
      }

      if (
        event.altKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.shiftKey &&
        event.key.toLowerCase() === 'w'
      ) {
        if (activeTabId !== LIST_TAB_ID) {
          event.preventDefault();
          closeTicketTab(activeTabId, { focusAdjacent: true });
        }
        return;
      }

      if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) {
        return;
      }

      const key = event.key.toLowerCase();
      if (key === 'c' && !readOnly) {
        event.preventDefault();
        setCreateInitialType(defaultCreateType);
        setCreateModalOpen(true);
      } else if (event.key === '/') {
        event.preventDefault();
        if (activeTabId !== LIST_TAB_ID) {
          setActiveTabId(LIST_TAB_ID);
          setPendingSearchFocus(true);
        } else {
          searchInputRef.current?.focus();
        }
      }
    }

    window.addEventListener('keydown', handleWorkspaceShortcut);
    return () => {
      window.removeEventListener('keydown', handleWorkspaceShortcut);
    };
  }, [activeTabId, activeView, closeTicketTab, createModalOpen, defaultCreateType, paletteOpen, readOnly]);

  const openTabEntries = useMemo<WorkspaceTabEntry[]>(() => {
    return openTabIds.map((id) => {
      const liveSummary = summariesById.get(id);
      if (liveSummary) {
        return {
          id,
          ticket_key: liveSummary.ticket_key,
          title: liveSummary.title,
          ticket_type: liveSummary.ticket_type,
        };
      }
      if (detail.ticket && detail.ticket.id === id) {
        return {
          id,
          ticket_key: detail.ticket.ticket_key,
          title: detail.ticket.title,
          ticket_type: detail.ticket.ticket_type,
        };
      }
      const fallback = reopenedFallbacks[id] ?? tabSnapshots[id];
      if (fallback) {
        return {
          id,
          ticket_key: fallback.ticket_key,
          title: fallback.title,
          ticket_type: fallback.ticket_type,
        };
      }
      return {
        id,
        ticket_key: '...',
        title: 'Loading ticket...',
      };
    });
  }, [detail.ticket, openTabIds, reopenedFallbacks, summariesById, tabSnapshots]);

  const activeTicket =
    detail.ticket ??
    (activeDetailTicketId ? (reopenedFallbacks[activeDetailTicketId] ?? null) : null);

  return (
    <TicketSchemaProvider schema={ticketSchema}>
      <TooltipProvider>
        <div
          className="flex h-dvh flex-col overflow-hidden bg-background text-foreground max-[900px]:h-auto max-[900px]:min-h-dvh max-[900px]:overflow-visible"
          data-workspace="ops"
        >
          <a
            href="#ops-main"
            className="skip-link sr-only focus:not-sr-only focus:fixed focus:top-3 focus:start-3 focus:z-[100] focus:rounded-[var(--radius-control)] focus:bg-primary focus:px-4 focus:py-2.5 focus:font-semibold focus:text-primary-foreground focus:no-underline"
          >
            Skip to main content
          </a>

          <SessionBanner confirmStop={leaveUnlessUnsent} />

          <header className="@container/ops-header shrink-0 border-b border-border bg-card px-4 py-2">
            <div className="grid grid-cols-1 items-center gap-x-4 gap-y-2 @min-[34rem]/ops-header:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
              <div className="flex min-w-0 flex-wrap items-center gap-2.5 justify-self-start @min-[34rem]/ops-header:col-span-3 @min-[66rem]/ops-header:col-span-1">
                <KineticLogoMark size={22} />
                <div className="flex items-baseline gap-2">
                  <span className="font-sans text-sm font-bold tracking-tight text-foreground">
                    kinet
                  </span>
                  <span className="text-border" aria-hidden="true">
                    /
                  </span>
                  <h1
                    id="ops-heading"
                    className="text-[1.0625rem] leading-[1.2941] font-bold tracking-[-0.01em] text-foreground"
                  >
                    Operator Workbench
                  </h1>
                </div>
                <OpsSyncStatusBadge />
              </div>

              <nav
                aria-label="Operator workspace"
                className="flex min-w-0 flex-wrap items-center justify-center-safe gap-2 justify-self-center-safe @min-[34rem]/ops-header:col-start-2"
              >
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => setPaletteOpen(true)}
                >
                  <Command className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Commands</span>
                  <kbd className="rounded border border-border bg-muted px-1.5 py-0.5 font-mono text-[0.6875rem] font-medium text-muted-foreground">
                    Ctrl+K
                  </kbd>
                </Button>

                <EditOnly>
                  <Button
                    type="button"
                    size="sm"
                    onClick={() => {
                      setCreateInitialType(defaultCreateType);
                      setCreateModalOpen(true);
                    }}
                  >
                    <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>New Ticket</span>
                  </Button>
                </EditOnly>
              </nav>

              <div className="flex shrink-0 items-center gap-2 justify-self-end @min-[34rem]/ops-header:col-start-3">
                <TenantSwitcher />
                <NotificationBell
                  buttonSize="sm"
                  onOpenTicket={(notification) => {
                    void handleOpenNotificationTicket(notification);
                  }}
                  onOpenHistory={() => navigateToView('notifications')}
                />

                <UserProfileMenu
                  compact
                  onOpenProfile={() => navigateToView('profile')}
                  onSignOut={() => leaveUnlessUnsent(onSignOut)}
                />
              </div>
            </div>
          </header>

          <main
            id="ops-main"
            tabIndex={-1}
            className="mx-auto flex min-h-0 w-full max-w-[104rem] flex-1 flex-col p-3.5 focus:outline-none"
          >
            <div className="grid min-h-0 flex-1 grid-cols-1 gap-3.5 min-[901px]:grid-cols-[15rem_minmax(0,1fr)]">
              <TicketSidebar
                selectedView={selectedSidebarView}
                archiveOpen={activeView === 'archive'}
                notificationsOpen={activeView === 'notifications'}
                unreadNotificationCount={unreadCount}
                usersOpen={activeView === 'users'}
                fieldsOpen={activeView === 'fields'}
                groupsOpen={activeView === 'groups'}
                queuesOpen={activeView === 'queues'}
                deliveryQueueOpen={activeView === 'deliveryQueue'}
                showUsersNav={isAdmin}
                totalCount={totalActiveTickets}
                countsByType={countsByType}
                queues={sidebarQueues}
                onSelectView={handleSelectSidebarView}
                onOpenArchive={() => {
                  setArchiveTargetRequest(null);
                  navigateToView('archive');
                }}
                onOpenNotifications={() => navigateToView('notifications')}
                onOpenUsers={isAdmin ? () => navigateToView('users') : undefined}
                onOpenFields={isAdmin ? () => navigateToView('fields') : undefined}
                onOpenGroups={isAdmin ? () => navigateToView('groups') : undefined}
                onOpenQueues={isAdmin ? () => navigateToView('queues') : undefined}
                onOpenDeliveryQueue={isAdmin ? () => navigateToView('deliveryQueue') : undefined}
              />

              <div
                className={cn(
                  'flex min-h-0 min-w-0 flex-col',
                  activeView === 'tickets' ? 'overflow-hidden' : 'overflow-y-auto',
                )}
              >
                {activeView === 'archive' ? (
                  <ArchiveSearchView
                    operators={operators}
                    usersById={usersById}
                    currentUserId={user?.id ?? ''}
                    initialTicketId={archiveTargetRequest?.ticketId ?? null}
                    initialTicketSeq={archiveTargetRequest?.seq}
                    onBackToActive={() => navigateToView('tickets')}
                    onTicketReopened={(reopenedTicket) => {
                      setReopenedFallbacks((prev) => ({
                        ...prev,
                        [reopenedTicket.id]: reopenedTicket,
                      }));
                      openTicketTab(reopenedTicket.id, reopenedTicket);
                    }}
                  />
                ) : activeView === 'notifications' ? (
                  <NotificationHistoryView
                    workspaceKey="ops"
                    allowedTypes={NOTIFICATION_TYPES}
                    backLabel="Back to Active Queue"
                    onBack={() => navigateToView('tickets')}
                    onOpenPreferences={() => navigateToView('profile')}
                    onOpenTicket={(notification) => {
                      void handleOpenNotificationTicket(notification);
                    }}
                  />
                ) : activeView === 'profile' ? (
                  <ProfileView
                    workspaceKey="ops"
                    backLabel="Back to Active Queue"
                    onBack={() => navigateToView('tickets')}
                  />
                ) : activeView === 'users' && isAdmin ? (
                  <UserManagementView
                    currentUserId={user?.id ?? ''}
                    onBackToActive={() => navigateToView('tickets')}
                    onSelfSessionRevoked={() => void onSignOut()}
                  />
                ) : activeView === 'groups' && isAdmin ? (
                  <UserGroupsView
                    groups={groups}
                    operators={operators}
                    usersById={usersById}
                    onBackToActive={() => navigateToView('tickets')}
                  />
                ) : activeView === 'queues' && isAdmin ? (
                  <QueuesView
                    queues={allQueues}
                    groups={groups}
                    operators={operators}
                    schema={ticketSchema}
                    onBackToActive={() => navigateToView('tickets')}
                  />
                ) : activeView === 'fields' && isAdmin ? (
                  <FieldCustomizationView onBackToActive={() => navigateToView('tickets')} />
                ) : activeView === 'deliveryQueue' && isAdmin ? (
                  <DeliveryQueueView onBack={() => navigateToView('tickets')} />
                ) : (
                  <WorkspaceTabs
                    activeTabId={activeTabId}
                    openTabs={openTabEntries}
                    onSelectTab={(tabId) => {
                      notificationNavSeqRef.current += 1;
                      setActiveTabId(tabId);
                    }}
                    onCloseTab={closeTicketTab}
                    focusRequest={tabFocusRequest}
                    listPanel={
                      <TicketList
                        tickets={tickets}
                        selectedTicketId={highlightedTicketId}
                        onSelectTicket={(id) => setHighlightedTicketId(id)}
                        onOpenTicket={(id) => openTicketTab(id)}
                        filters={listFilters}
                        onFiltersChange={handleListFiltersChange}
                        operators={operators}
                        usersById={usersById}
                        groups={groups}
                        isLoading={listLoading}
                        keyboardNavigationEnabled={
                          activeView === 'tickets' &&
                          activeTabId === LIST_TAB_ID &&
                          !createModalOpen &&
                          !paletteOpen
                        }
                        searchInputRef={searchInputRef}
                        hideTypeFilter={true}
                        viewTitle={activeQueueLabel}
                      />
                    }
                    detailPanel={
                      <TicketDetail
                        ticket={activeTicket}
                        comments={detail.comments}
                        links={detail.links}
                        attachments={detail.attachments}
                        watchers={detail.watchers}
                        currentUserId={user?.id ?? ''}
                        operators={operators}
                        usersById={usersById}
                        groups={groups}
                        isLoading={detail.isLoading}
                        onSelectTicket={(id) => openTicketTab(id)}
                      />
                    }
                  />
                )}
              </div>
            </div>
          </main>

          <CreateTicketModal
            open={createModalOpen}
            onClose={() => setCreateModalOpen(false)}
            initialTicketType={createInitialType}
            users={users}
            operators={operators}
            currentUserId={user?.id ?? ''}
            onCreated={(newId) => {
              openTicketTab(newId);
            }}
          />

          <CommandPalette
            open={paletteOpen}
            onOpenChange={(nextOpen) => {
              if (nextOpen) {
                setCreateModalOpen(false);
              }
              setPaletteOpen(nextOpen);
            }}
            onSelectTicket={(id) => {
              openTicketTab(id);
            }}
            onCreateTicket={
              readOnly
                ? undefined
                : (ticketType) => {
                    setCreateInitialType(ticketType);
                    setCreateModalOpen(true);
                  }
            }
            onOpenArchive={() => {
              setArchiveTargetRequest(null);
              navigateToView('archive');
            }}
            onOpenUsers={isAdmin ? () => navigateToView('users') : undefined}
            onOpenFields={isAdmin ? () => navigateToView('fields') : undefined}
          />

          <AlertDialog
            open={discarding !== null}
            onOpenChange={(open) => {
              if (!open) {
                setDiscarding(null);
              }
            }}
          >
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>Discard unsent changes?</AlertDialogTitle>
                <AlertDialogDescription>
                  Some of your changes have not reached the server yet. If you leave now, they are
                  lost. To keep them, cancel and try again once they have been sent.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction onClick={() => void discarding?.leave()}>
                  Discard and leave
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>

          <ConflictToast
            connector={connector ?? undefined}
            suppressed={createModalOpen || paletteOpen || discarding !== null}
          />
        </div>
      </TooltipProvider>
    </TicketSchemaProvider>
  );
}

/**
 * Operator Workbench root component managing PowerSync local database lifecycle
 * for workbench-authorized (`admin` and `operator`) sessions.
 */
export default function OpsApp() {
  const { user, tenant, logout, ensureFreshToken } = useAuth();
  const db = useMemo(() => getOpsDatabase(), []);
  const connector = useMemo(
    () => new KinetPowerSyncConnector({ ensureFreshToken }),
    [ensureFreshToken],
  );

  const sessionKey =
    user && canOpenWorkbench(user.role, tenant) ? localSessionKey(user, tenant) : null;
  const isSuperAdmin = user?.role === 'super_admin';

  useEffect(() => {
    document.title = 'Operator Workbench | kinet';
  }, []);

  useEffect(() => {
    let cancelled = false;

    if (!sessionKey) {
      void enqueueLifecycle(() => db.disconnectAndClear().catch(() => undefined));
      return () => {
        cancelled = true;
      };
    }

    void enqueueLifecycle(() =>
      ensureOperatorDatabaseSession(db, connector, sessionKey, () => cancelled).catch(
        () => undefined,
      ),
    );

    return () => {
      cancelled = true;
      // Leaving for another identity (impersonation ended, tenant left) must not leave the
      // tenant's data behind. An expired session keeps it, with any unsent edits, for the
      // same user's next sign-in. A browsing super admin has no edits to keep, and nothing
      // clears the data once they are back in Platform Administration.
      const nextUser = getCurrentUser();
      const replaced =
        nextUser !== null && localSessionKey(nextUser, getCurrentTenant()) !== sessionKey;
      void enqueueLifecycle(() =>
        (replaced || isSuperAdmin ? db.disconnectAndClear() : db.disconnect()).catch(() => undefined),
      );
    };
  }, [sessionKey, isSuperAdmin, db, connector]);

  const handleSignOut = useCallback(async () => {
    await enqueueLifecycle(() => db.disconnectAndClear().catch(() => undefined));
    try {
      await logout();
    } catch {
      // AuthContext keeps pendingLogout persisted and surfaces a retryable warning on /login.
    }
  }, [db, logout]);

  return (
    <PowerSyncContext.Provider value={db}>
      <OpsConnectorContext.Provider value={connector}>
        {/* Open tabs and filters belong to one session's data. */}
        <OpsWorkspaceShell key={sessionKey} onSignOut={handleSignOut} />
      </OpsConnectorContext.Provider>
    </PowerSyncContext.Provider>
  );
}
