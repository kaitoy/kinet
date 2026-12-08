import {
  TICKET_KEY_PREFIXES,
  TICKET_TYPES,
  TICKET_TYPE_LABELS,
  type TicketType,
} from '../../shared/types';

/** Ticket queue selection in the Operator Workbench sidebar. */
export type SidebarTicketView = 'all' | TicketType;

/** Props for {@link TicketSidebar}. */
export interface TicketSidebarProps {
  /** Currently selected ticket type queue (`'all'` for All Tickets). */
  selectedView: SidebarTicketView;
  /** Whether the Archive Search view is currently active. */
  archiveOpen: boolean;
  /** Whether the User Management view is currently active. */
  usersOpen?: boolean;
  /** Whether the Ticket Fields customization view is currently active. */
  fieldsOpen?: boolean;
  /** Whether the Administration navigation section should be shown (admin-only). */
  showUsersNav?: boolean;
  /** Total active ticket count across all types from local SQLite. */
  totalCount: number;
  /** Active ticket counts keyed by ITSM ticket type from local SQLite. */
  countsByType: Record<TicketType, number>;
  /** Called when the operator selects All Tickets or a specific ticket type. */
  onSelectView: (view: SidebarTicketView) => void;
  /** Called when the operator selects Archive Search in the sidebar. */
  onOpenArchive: () => void;
  /** Called when an admin selects Users in the sidebar. */
  onOpenUsers?: () => void;
  /** Called when an admin selects Ticket Fields in the sidebar. */
  onOpenFields?: () => void;
}

/**
 * Left navigation sidebar for the Operator Workbench displaying All Tickets,
 * the six ITSM ticket types with live active counts, Archive Search access,
 * and admin-only User Management & Ticket Fields navigation.
 */
export function TicketSidebar({
  selectedView,
  archiveOpen,
  usersOpen = false,
  fieldsOpen = false,
  showUsersNav = false,
  totalCount,
  countsByType,
  onSelectView,
  onOpenArchive,
  onOpenUsers,
  onOpenFields,
}: TicketSidebarProps) {
  const showQueueSelection = !archiveOpen && !usersOpen && !fieldsOpen;

  return (
    <aside className="ops-sidebar" aria-label="Ticket views">
      <nav aria-label="Ticket types" className="ops-sidebar-nav">
        <div className="ops-sidebar-section">
          <h2 className="ops-sidebar-heading">Queues</h2>
          <ul className="ops-sidebar-list">
            <li>
              <button
                type="button"
                className={`ops-sidebar-item${showQueueSelection && selectedView === 'all' ? ' is-active' : ''}`}
                aria-current={showQueueSelection && selectedView === 'all' ? 'page' : undefined}
                onClick={() => onSelectView('all')}
              >
                <span className="ops-sidebar-item-main">
                  <span className="ops-sidebar-prefix ops-sidebar-prefix-all">ALL</span>
                  <span className="ops-sidebar-label">All Tickets</span>
                </span>
                <span className="ops-sidebar-count">{totalCount}</span>
              </button>
            </li>

            {TICKET_TYPES.map((type) => {
              const isSelected = showQueueSelection && selectedView === type;
              const count = countsByType[type] ?? 0;

              return (
                <li key={type}>
                  <button
                    type="button"
                    className={`ops-sidebar-item${isSelected ? ' is-active' : ''}`}
                    aria-current={isSelected ? 'page' : undefined}
                    onClick={() => onSelectView(type)}
                  >
                    <span className="ops-sidebar-item-main">
                      <span className={`ops-sidebar-prefix ops-type-${type}`}>
                        {TICKET_KEY_PREFIXES[type]}
                      </span>
                      <span className="ops-sidebar-label">{TICKET_TYPE_LABELS[type]}</span>
                    </span>
                    <span className="ops-sidebar-count">{count}</span>
                  </button>
                </li>
              );
            })}
          </ul>
        </div>

        <div className="ops-sidebar-section ops-sidebar-section-secondary">
          <h2 className="ops-sidebar-heading">History</h2>
          <ul className="ops-sidebar-list">
            <li>
              <button
                type="button"
                className={`ops-sidebar-item${archiveOpen && !usersOpen && !fieldsOpen ? ' is-active' : ''}`}
                aria-current={archiveOpen && !usersOpen && !fieldsOpen ? 'page' : undefined}
                onClick={onOpenArchive}
              >
                <span className="ops-sidebar-item-main">
                  <span className="ops-sidebar-prefix ops-sidebar-prefix-archive">ARC</span>
                  <span className="ops-sidebar-label">Archive Search</span>
                </span>
              </button>
            </li>
          </ul>
        </div>

        {showUsersNav && (onOpenUsers || onOpenFields) && (
          <div className="ops-sidebar-section ops-sidebar-section-secondary">
            <h2 className="ops-sidebar-heading">Administration</h2>
            <ul className="ops-sidebar-list">
              {onOpenUsers && (
                <li>
                  <button
                    type="button"
                    className={`ops-sidebar-item${usersOpen ? ' is-active' : ''}`}
                    aria-current={usersOpen ? 'page' : undefined}
                    onClick={onOpenUsers}
                  >
                    <span className="ops-sidebar-item-main">
                      <span className="ops-sidebar-prefix ops-sidebar-prefix-users">USR</span>
                      <span className="ops-sidebar-label">Users</span>
                    </span>
                  </button>
                </li>
              )}
              {onOpenFields && (
                <li>
                  <button
                    type="button"
                    className={`ops-sidebar-item${fieldsOpen ? ' is-active' : ''}`}
                    aria-current={fieldsOpen ? 'page' : undefined}
                    onClick={onOpenFields}
                  >
                    <span className="ops-sidebar-item-main">
                      <span className="ops-sidebar-prefix ops-sidebar-prefix-users">FLD</span>
                      <span className="ops-sidebar-label">Ticket Fields</span>
                    </span>
                  </button>
                </li>
              )}
            </ul>
          </div>
        )}
      </nav>
    </aside>
  );
}
