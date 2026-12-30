import { Badge } from '@/components/ui/badge';
import { Separator } from '@/components/ui/separator';
import { cn } from '@/lib/utils';
import {
  TICKET_KEY_PREFIXES,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type TicketType,
} from '@/shared/types';
import type { SidebarQueue, SidebarQueueView } from '../sidebarQueues';

/** Ticket queue selection in the Operator Workbench sidebar. */
export type SidebarTicketView = 'all' | TicketType | SidebarQueueView;

/** Props for {@link TicketSidebar}. */
export interface TicketSidebarProps {
  /** Currently selected ticket type queue (`'all'` for All Tickets). */
  selectedView: SidebarTicketView;
  /** Whether the Archive Search view is currently active. */
  archiveOpen: boolean;
  /** Whether the Notifications history view is currently active. */
  notificationsOpen?: boolean;
  /** Unread system notification count displayed as a badge on the Notifications nav item. */
  unreadNotificationCount?: number;
  /** Whether the User Management view is currently active. */
  usersOpen?: boolean;
  /** Whether the Ticket Fields customization view is currently active. */
  fieldsOpen?: boolean;
  /** Whether the User Groups management view is currently active. */
  groupsOpen?: boolean;
  /** Whether the Queues management view is currently active. */
  queuesOpen?: boolean;
  /** Whether the Approval Policies management view is currently active. */
  approvalPoliciesOpen?: boolean;
  /** Whether the Delivery Queue admin view is currently active. */
  deliveryQueueOpen?: boolean;
  /** Whether the Administration navigation section should be shown (admin-only). */
  showUsersNav?: boolean;
  /** Total active ticket count across all types from local SQLite. */
  totalCount: number;
  /** Active ticket counts keyed by ITSM ticket type from local SQLite. */
  countsByType: Record<TicketType, number>;
  /** Built-in shortcuts and visible custom queues with live counts. */
  queues?: readonly SidebarQueue[];
  /** Called when the operator selects All Tickets or a specific ticket type. */
  onSelectView: (view: SidebarTicketView) => void;
  /** Called when the operator selects Archive Search in the sidebar. */
  onOpenArchive: () => void;
  /** Called when the operator selects Notifications in the sidebar. */
  onOpenNotifications?: () => void;
  /** Called when an admin selects Users in the sidebar. */
  onOpenUsers?: () => void;
  /** Called when an admin selects Ticket Fields in the sidebar. */
  onOpenFields?: () => void;
  /** Called when an admin selects User Groups in the sidebar. */
  onOpenGroups?: () => void;
  /** Called when an admin selects Queues in the sidebar. */
  onOpenQueues?: () => void;
  /** Called when an admin selects Approval Policies in the sidebar. */
  onOpenApprovalPolicies?: () => void;
  /** Called when an admin selects Delivery Queue in the sidebar. */
  onOpenDeliveryQueue?: () => void;
}

const TICKET_TYPE_PREFIX_CLASSES: Record<TicketType, string> = {
  incident:
    'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
  change_request:
    'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
  inquiry:
    'border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)]',
  problem:
    'border-[var(--color-problem-border)] bg-[var(--color-problem-bg)] text-[var(--color-problem-fg)]',
  release:
    'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
  request:
    'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
};

const NEUTRAL_PREFIX_CLASS = 'border-border bg-muted text-muted-foreground';

interface SidebarNavButtonProps {
  active: boolean;
  prefix: string;
  prefixClassName?: string;
  label: string;
  count?: number;
  onClick: () => void;
}

function SidebarNavButton({
  active,
  prefix,
  prefixClassName = NEUTRAL_PREFIX_CLASS,
  label,
  count,
  onClick,
}: SidebarNavButtonProps) {
  return (
    <button
      type="button"
      aria-current={active ? 'page' : undefined}
      onClick={onClick}
      className={cn(
        'relative flex min-h-[var(--control-height)] w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-control)] border px-2.5 py-1.5 text-start text-sm font-semibold focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring max-[900px]:w-auto [@media(pointer:coarse)]:min-h-[3.25rem]',
        active
          ? 'border-[var(--color-accent-border)] bg-sidebar-accent text-sidebar-accent-foreground before:absolute before:inset-y-1.5 before:start-0 before:border-s-[3px] before:border-primary'
          : 'border-transparent bg-transparent text-sidebar-foreground hover:bg-muted',
      )}
    >
      <span className="inline-flex min-w-0 items-center gap-2">
        <span
          className={cn(
            'shrink-0 rounded-[var(--radius-xs)] border px-1.5 py-px font-mono text-[0.71875rem] leading-[1.3913] font-semibold tabular-nums',
            prefixClassName,
          )}
        >
          {prefix}
        </span>
        <span className="truncate">{label}</span>
      </span>
      {count !== undefined && (
        <Badge
          variant="secondary"
          className={cn(
            'h-auto min-w-6 justify-center border-transparent px-1.5 py-px font-mono text-[0.71875rem] leading-[1.3913] font-semibold tabular-nums',
            active ? 'bg-card text-sidebar-accent-foreground' : 'bg-muted text-muted-foreground',
          )}
        >
          {count}
        </Badge>
      )}
    </button>
  );
}

/**
 * Left navigation sidebar for the Operator Workbench displaying All Tickets,
 * the six ITSM ticket types and built-in/custom queues with live active counts,
 * Archive Search and Notifications history access, and admin-only Users,
 * User Groups, Queues, Approval Policies, Ticket Fields & Delivery Queue navigation.
 */
export function TicketSidebar({
  selectedView,
  archiveOpen,
  notificationsOpen = false,
  unreadNotificationCount,
  usersOpen = false,
  fieldsOpen = false,
  groupsOpen = false,
  queuesOpen = false,
  approvalPoliciesOpen = false,
  deliveryQueueOpen = false,
  showUsersNav = false,
  totalCount,
  countsByType,
  queues = [],
  onSelectView,
  onOpenArchive,
  onOpenNotifications,
  onOpenUsers,
  onOpenFields,
  onOpenGroups,
  onOpenQueues,
  onOpenApprovalPolicies,
  onOpenDeliveryQueue,
}: TicketSidebarProps) {
  const showQueueSelection =
    !archiveOpen &&
    !notificationsOpen &&
    !usersOpen &&
    !fieldsOpen &&
    !groupsOpen &&
    !queuesOpen &&
    !approvalPoliciesOpen &&
    !deliveryQueueOpen;
  const showAdminSection = Boolean(
    showUsersNav &&
      (onOpenUsers ||
        onOpenFields ||
        onOpenGroups ||
        onOpenQueues ||
        onOpenApprovalPolicies ||
        onOpenDeliveryQueue),
  );

  return (
    <aside
      aria-label="Ticket views"
      className="min-h-0 overflow-y-auto overscroll-contain rounded-[var(--radius-panel)] border border-sidebar-border border-r border-r-sidebar-border bg-sidebar p-3 text-sidebar-foreground [scrollbar-gutter:stable]"
    >
      <nav aria-label="Ticket types" className="flex flex-col gap-3">
        <div className="flex flex-col gap-1.5">
          <h2 className="px-2 text-[0.71875rem] font-bold tracking-[0.05em] text-muted-foreground uppercase">
            Queues
          </h2>
          <ul className="flex flex-col gap-1 max-[900px]:flex-row max-[900px]:flex-wrap">
            <li>
              <SidebarNavButton
                active={showQueueSelection && selectedView === 'all'}
                prefix="ALL"
                label="All Tickets"
                count={totalCount}
                onClick={() => onSelectView('all')}
              />
            </li>

            {TICKET_TYPES.map((type) => (
              <li key={type}>
                <SidebarNavButton
                  active={showQueueSelection && selectedView === type}
                  prefix={TICKET_KEY_PREFIXES[type]}
                  prefixClassName={TICKET_TYPE_PREFIX_CLASSES[type]}
                  label={TICKET_TYPE_LABELS[type]}
                  count={countsByType[type] ?? 0}
                  onClick={() => onSelectView(type)}
                />
              </li>
            ))}
          </ul>
        </div>

        {queues.length > 0 && (
          <>
            <Separator />
            <div className="flex flex-col gap-1.5">
              <h2 className="px-2 text-[0.71875rem] font-bold tracking-[0.05em] text-muted-foreground uppercase">
                Views
              </h2>
              <ul className="flex flex-col gap-1 max-[900px]:flex-row max-[900px]:flex-wrap">
                {queues.map((queue) => (
                  <li key={queue.view}>
                    <SidebarNavButton
                      active={showQueueSelection && selectedView === queue.view}
                      prefix={queue.prefix}
                      label={queue.label}
                      count={queue.count}
                      onClick={() => onSelectView(queue.view)}
                    />
                  </li>
                ))}
              </ul>
            </div>
          </>
        )}

        <Separator />

        <div className="flex flex-col gap-1.5">
          <h2 className="px-2 text-[0.71875rem] font-bold tracking-[0.05em] text-muted-foreground uppercase">
            History
          </h2>
          <ul className="flex flex-col gap-1 max-[900px]:flex-row max-[900px]:flex-wrap">
            <li>
              <SidebarNavButton
                active={archiveOpen}
                prefix="ARC"
                label="Archive Search"
                onClick={onOpenArchive}
              />
            </li>
            {onOpenNotifications && (
              <li>
                <SidebarNavButton
                  active={notificationsOpen}
                  prefix="NTF"
                  label="Notifications"
                  count={
                    unreadNotificationCount && unreadNotificationCount > 0
                      ? unreadNotificationCount
                      : undefined
                  }
                  onClick={onOpenNotifications}
                />
              </li>
            )}
          </ul>
        </div>

        {showAdminSection && (
          <>
            <Separator />
            <div className="flex flex-col gap-1.5">
              <h2 className="px-2 text-[0.71875rem] font-bold tracking-[0.05em] text-muted-foreground uppercase">
                Administration
              </h2>
              <ul className="flex flex-col gap-1 max-[900px]:flex-row max-[900px]:flex-wrap">
                {onOpenUsers && (
                  <li>
                    <SidebarNavButton
                      active={usersOpen}
                      prefix="USR"
                      label="Users"
                      onClick={onOpenUsers}
                    />
                  </li>
                )}
                {onOpenGroups && (
                  <li>
                    <SidebarNavButton
                      active={groupsOpen}
                      prefix="GRP"
                      label="User Groups"
                      onClick={onOpenGroups}
                    />
                  </li>
                )}
                {onOpenQueues && (
                  <li>
                    <SidebarNavButton
                      active={queuesOpen}
                      prefix="QUE"
                      label="Queues"
                      onClick={onOpenQueues}
                    />
                  </li>
                )}
                {onOpenApprovalPolicies && (
                  <li>
                    <SidebarNavButton
                      active={approvalPoliciesOpen}
                      prefix="POL"
                      label="Approval Policies"
                      onClick={onOpenApprovalPolicies}
                    />
                  </li>
                )}
                {onOpenFields && (
                  <li>
                    <SidebarNavButton
                      active={fieldsOpen}
                      prefix="FLD"
                      label="Ticket Fields"
                      onClick={onOpenFields}
                    />
                  </li>
                )}
                {onOpenDeliveryQueue && (
                  <li>
                    <SidebarNavButton
                      active={deliveryQueueOpen}
                      prefix="EML"
                      label="Delivery Queue"
                      onClick={onOpenDeliveryQueue}
                    />
                  </li>
                )}
              </ul>
            </div>
          </>
        )}
      </nav>
    </aside>
  );
}
