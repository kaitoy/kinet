import {
  DEFAULT_TICKET_SCHEMA,
  formatPriorityLabel,
  formatStatusLabel,
} from '../shared/ticketSchema';
import { TICKET_TYPE_LABELS, type TicketRecord, type TicketSchemaBundle } from '../shared/types';
import { formatPortalDate } from './portalFormat';

export interface PortalTicketListProps {
  tickets: TicketRecord[];
  /** Active portal ticket schema (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  loading: boolean;
  error: string | null;
  onSelectTicket: (ticketId: string) => void;
  onNewTicket: () => void;
  onRetry?: () => void;
}

export function PortalTicketList({
  tickets,
  schema = DEFAULT_TICKET_SCHEMA,
  loading,
  error,
  onSelectTicket,
  onNewTicket,
  onRetry,
}: PortalTicketListProps) {
  return (
    <section className="shell-panel portal-panel" aria-labelledby="portal-list-heading">
      <div className="portal-toolbar">
        <div className="portal-toolbar-heading">
          <h2 id="portal-list-heading">My Tickets</h2>
          <span className="portal-count-meta">
            {tickets.length} {tickets.length === 1 ? 'ticket' : 'tickets'}
          </span>
        </div>
        <button type="button" className="btn btn-primary portal-action-btn" onClick={onNewTicket}>
          New Request / Inquiry
        </button>
      </div>

      {error ? (
        <div role="alert" className="form-alert portal-alert-row">
          <span>{error}</span>
          {onRetry ? (
            <button type="button" className="btn btn-secondary ops-btn-compact" onClick={onRetry}>
              Retry
            </button>
          ) : null}
        </div>
      ) : null}

      {loading && tickets.length === 0 ? (
        <div className="portal-loading-state" aria-busy="true">
          <progress aria-label="Loading your tickets" />
          <p>Loading your tickets...</p>
        </div>
      ) : null}

      {!loading && !error && tickets.length === 0 ? (
        <div className="portal-empty-state">
          <p>You have not submitted any inquiries or service requests yet.</p>
          <button type="button" className="btn btn-secondary" onClick={onNewTicket}>
            Submit Your First Request / Inquiry
          </button>
        </div>
      ) : null}

      {tickets.length > 0 ? (
        <ul className="portal-ticket-list">
          {tickets.map((ticket) => (
            <li key={ticket.id} className="portal-ticket-item">
              <button
                type="button"
                className="portal-ticket-card"
                onClick={() => onSelectTicket(ticket.id)}
              >
                <div className="portal-ticket-card-top">
                  <span className="ops-ticket-key">{ticket.ticket_key}</span>
                  <span className="ops-badge">{TICKET_TYPE_LABELS[ticket.ticket_type]}</span>
                  <span className={`ops-status-pill portal-status-${ticket.status}`}>
                    {formatStatusLabel(schema, ticket.ticket_type, ticket.status)}
                  </span>
                  <span className={`ops-badge ops-prio-${ticket.priority}`}>
                    {formatPriorityLabel(schema, ticket.priority)}
                  </span>
                </div>
                <span className="portal-ticket-title">{ticket.title}</span>
                <span className="portal-ticket-updated">
                  Updated {formatPortalDate(ticket.updated_at)}
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
