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
  /** Total active ticket count across all types from local SQLite. */
  totalCount: number;
  /** Active ticket counts keyed by ITSM ticket type from local SQLite. */
  countsByType: Record<TicketType, number>;
  /** Called when the operator selects All Tickets or a specific ticket type. */
  onSelectView: (view: SidebarTicketView) => void;
  /** Called when the operator selects Archive Search in the sidebar. */
  onOpenArchive: () => void;
}

/**
 * Left navigation sidebar for the Operator Workbench displaying All Tickets,
 * the six ITSM ticket types with live active counts, and Archive Search access.
 */
export function TicketSidebar({
  selectedView,
  archiveOpen,
  totalCount,
  countsByType,
  onSelectView,
  onOpenArchive,
}: TicketSidebarProps) {
  return (
    <aside className="ops-sidebar" aria-label="Ticket views">
      <nav aria-label="Ticket types" className="ops-sidebar-nav">
        <div className="ops-sidebar-section">
          <h2 className="ops-sidebar-heading">Queues</h2>
          <ul className="ops-sidebar-list">
            <li>
              <button
                type="button"
                className={`ops-sidebar-item${!archiveOpen && selectedView === 'all' ? ' is-active' : ''}`}
                aria-current={!archiveOpen && selectedView === 'all' ? 'page' : undefined}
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
              const isSelected = !archiveOpen && selectedView === type;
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
                className={`ops-sidebar-item${archiveOpen ? ' is-active' : ''}`}
                aria-current={archiveOpen ? 'page' : undefined}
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
      </nav>
    </aside>
  );
}
