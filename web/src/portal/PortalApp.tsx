import { useCallback, useEffect, useRef, useState } from 'react';
import { Navigate, Route, Routes, useNavigate, useParams } from 'react-router-dom';
import { useAuth } from '../auth/AuthContext';
import { apiFetch } from '../shared/api';
import type { TicketRecord } from '../shared/types';
import { PortalCreateTicket } from './PortalCreateTicket';
import { PortalTicketDetail } from './PortalTicketDetail';
import { PortalTicketList } from './PortalTicketList';
import { getPortalErrorMessage, isAbortError } from './portalFormat';

interface PortalTicketListResponse {
  items: TicketRecord[];
}

function PortalTicketDetailRoute({
  onBack,
  onTicketUpdated,
}: {
  onBack: () => void;
  onTicketUpdated: (ticket: TicketRecord) => void;
}) {
  const { ticketId } = useParams<{ ticketId: string }>();
  if (!ticketId) {
    return <Navigate to="/portal" replace />;
  }
  return (
    <PortalTicketDetail
      ticketId={ticketId}
      onBack={onBack}
      onTicketUpdated={onTicketUpdated}
    />
  );
}

export default function PortalApp() {
  const { user, logout } = useAuth();
  const navigate = useNavigate();
  const listControllerRef = useRef<AbortController | null>(null);

  const [tickets, setTickets] = useState<TicketRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [listError, setListError] = useState<string | null>(null);

  useEffect(() => {
    document.title = 'Requester Portal | kinet';
  }, []);

  const loadTickets = useCallback(() => {
    listControllerRef.current?.abort();
    const controller = new AbortController();
    listControllerRef.current = controller;

    setLoading(true);
    setListError(null);

    void apiFetch<PortalTicketListResponse>('/api/v1/portal/tickets', {
      signal: controller.signal,
    })
      .then((data) => {
        if (!controller.signal.aborted) {
          setTickets(data.items);
        }
      })
      .catch((err) => {
        if (isAbortError(err) || controller.signal.aborted) {
          return;
        }
        setListError(getPortalErrorMessage(err, 'Unable to load your tickets.'));
      })
      .finally(() => {
        if (!controller.signal.aborted) {
          setLoading(false);
        }
      });
  }, []);

  useEffect(() => {
    loadTickets();
    return () => {
      listControllerRef.current?.abort();
    };
  }, [loadTickets]);

  const handleCreated = useCallback(
    (created: TicketRecord) => {
      setTickets((prev) => [created, ...prev.filter((item) => item.id !== created.id)]);
      navigate(`/portal/tickets/${encodeURIComponent(created.id)}`);
    },
    [navigate],
  );

  const handleTicketUpdated = useCallback((updated: TicketRecord) => {
    setTickets((prev) => prev.map((item) => (item.id === updated.id ? updated : item)));
  }, []);

  const handleBackToList = useCallback(() => {
    navigate('/portal');
    loadTickets();
  }, [navigate, loadTickets]);

  return (
    <div className="app-shell">
      <a href="#portal-heading" className="skip-link visually-hidden">
        Skip to main content
      </a>
      <header className="app-header">
        <div className="app-header-brand">
          <span>kinet</span>
          <span className="role-badge">{user?.role ?? 'requester'}</span>
        </div>
        <nav aria-label="Requester portal" className="app-header-nav">
          <span className="app-user-meta">
            {user?.display_name} ({user?.email})
          </span>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => void logout().catch(() => undefined)}
          >
            Sign Out
          </button>
        </nav>
      </header>
      <main id="portal-main" className="app-main portal-main">
        <div className="portal-page-intro">
          <h1 id="portal-heading" tabIndex={-1}>
            Requester Portal
          </h1>
          <p>
            Submit and track your inquiries and service requests.
          </p>
        </div>

        <Routes>
          <Route
            index
            element={
              <PortalTicketList
                tickets={tickets}
                loading={loading}
                error={listError}
                onSelectTicket={(ticketId) => navigate(`/portal/tickets/${encodeURIComponent(ticketId)}`)}
                onNewTicket={() => navigate('/portal/new')}
                onRetry={loadTickets}
              />
            }
          />
          <Route
            path="new"
            element={
              <PortalCreateTicket
                onCreated={handleCreated}
                onCancel={() => navigate('/portal')}
              />
            }
          />
          <Route
            path="tickets/:ticketId"
            element={
              <PortalTicketDetailRoute
                onBack={handleBackToList}
                onTicketUpdated={handleTicketUpdated}
              />
            }
          />
          <Route path="*" element={<Navigate to="/portal" replace />} />
        </Routes>
      </main>
    </div>
  );
}
