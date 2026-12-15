import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '../shared/DesignPrimitives';
import { DEFAULT_TICKET_SCHEMA } from '../shared/ticketSchema';
import type { TicketRecord, TicketSchemaBundle } from '../shared/types';
import { formatPortalDate } from './portalFormat';

/** Props for {@link PortalTicketList}. */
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

/**
 * Requester Portal ticket list displaying the user's Inquiries and Service Requests
 * as tactile cards with semantic status, type, and priority pills.
 */
export function PortalTicketList({
  tickets,
  schema = DEFAULT_TICKET_SCHEMA,
  loading,
  error,
  onSelectTicket,
  onNewTicket,
  onRetry,
}: PortalTicketListProps) {
  const showLoading = useDelayedPending(loading && tickets.length === 0);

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
            <button type="button" className="btn btn-secondary" onClick={onRetry}>
              Retry
            </button>
          ) : null}
        </div>
      ) : null}

      {showLoading ? (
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
                  <TicketTypeBadge ticketType={ticket.ticket_type} />
                  <StatusPill
                    schema={schema}
                    ticketType={ticket.ticket_type}
                    status={ticket.status}
                  />
                  <PriorityBadge schema={schema} priority={ticket.priority} />
                </div>
                <span className="portal-ticket-title">{ticket.title}</span>
                <time className="portal-ticket-updated" dateTime={ticket.updated_at}>
                  Updated {formatPortalDate(ticket.updated_at)}
                </time>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
