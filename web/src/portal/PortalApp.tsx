import { useCallback, useEffect, useRef, useState } from 'react';
import { Navigate, Route, Routes, useNavigate, useParams } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import { TooltipProvider } from '@/components/ui/tooltip';
import { KineticLogoMark, RoleBadge } from '@/shared/DesignPrimitives';
import { ProfileView } from '@/shared/ProfileView';
import { SessionBanner } from '@/shared/SessionBanner';
import { UserProfileMenu } from '@/shared/UserProfileMenu';
import { apiFetch } from '@/shared/api';
import { NotificationBell } from '@/shared/notifications/NotificationBell';
import { NotificationHistoryView } from '@/shared/notifications/NotificationHistoryView';
import { NotificationsProvider } from '@/shared/notifications/NotificationsContext';
import { useWorkspaceTheme } from '@/shared/theme';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import type { NotificationType, TicketRecord, TicketSchemaBundle } from '@/shared/types';
import { PortalCreateTicket } from './PortalCreateTicket';
import { PortalTicketDetail } from './PortalTicketDetail';
import { PortalTicketList } from './PortalTicketList';
import { getPortalErrorMessage, isAbortError } from './portalFormat';

interface PortalTicketListResponse {
  items: TicketRecord[];
}

const PORTAL_NOTIFICATION_TYPES: readonly NotificationType[] = [
  'ticket_created',
  'ticket_status_changed',
  'public_comment_added',
];

function PortalTicketDetailRoute({
  schema,
  onBack,
  onTicketUpdated,
  currentUserId,
}: {
  schema: TicketSchemaBundle;
  onBack: () => void;
  onTicketUpdated: (ticket: TicketRecord) => void;
  currentUserId: string;
}) {
  const { ticketId } = useParams<{ ticketId: string }>();
  if (!ticketId) {
    return <Navigate to="/portal" replace />;
  }
  return (
    <PortalTicketDetail
      ticketId={ticketId}
      schema={schema}
      onBack={onBack}
      onTicketUpdated={onTicketUpdated}
      currentUserId={currentUserId}
    />
  );
}

/**
 * Root Requester Portal shell providing single-origin REST-only ticket submission
 * and tracking inside the warm `portal` workspace sub-theme with zero WASM/PowerSync weight.
 */
export default function PortalApp() {
  useWorkspaceTheme('portal');

  const { user, logout } = useAuth();
  // `RequireRole` only renders the portal for a signed-in requester.
  const currentUserId = user?.id ?? '';
  const navigate = useNavigate();
  const listControllerRef = useRef<AbortController | null>(null);

  const [tickets, setTickets] = useState<TicketRecord[]>([]);
  const [schema, setSchema] = useState<TicketSchemaBundle>(DEFAULT_TICKET_SCHEMA);
  const [loading, setLoading] = useState(true);
  const [listError, setListError] = useState<string | null>(null);

  useEffect(() => {
    document.title = 'Requester Portal | kinet';
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    void apiFetch<TicketSchemaBundle>('/api/v1/portal/schema', {
      signal: controller.signal,
    })
      .then((data) => {
        if (!controller.signal.aborted && Array.isArray(data.fields) && data.fields.length > 0) {
          setSchema(data);
        }
      })
      .catch(() => {
        // Gracefully keep DEFAULT_TICKET_SCHEMA fallback if schema endpoint is unavailable.
      });
    return () => {
      controller.abort();
    };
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
    <NotificationsProvider userId={user?.id ?? null}>
      <TooltipProvider>
        <div
          className="flex min-h-dvh flex-col bg-background text-foreground"
          data-workspace="portal"
        >
          <a
            href="#portal-main"
            className="skip-link sr-only focus:not-sr-only focus:fixed focus:top-3 focus:start-3 focus:z-[100] focus:rounded-[var(--radius-control)] focus:bg-primary focus:px-4 focus:py-2.5 focus:font-semibold focus:text-primary-foreground focus:no-underline"
          >
            Skip to main content
          </a>

          <SessionBanner />

          <header className="sticky top-0 z-30 border-b border-border bg-card">
            <div className="mx-auto flex w-full max-w-[60rem] flex-wrap items-center justify-between gap-x-4 gap-y-2 px-6 py-3">
              <div className="flex items-center gap-2.5">
                <KineticLogoMark size={22} />
                <span className="font-sans text-base font-bold tracking-tight text-foreground">
                  kinet
                </span>
                <RoleBadge role={user?.role ?? 'requester'} variant="header" />
              </div>

              <nav aria-label="Requester portal" className="flex flex-wrap items-center gap-2.5">
                <NotificationBell
                  onOpenTicket={(notification) =>
                    navigate(`/portal/tickets/${encodeURIComponent(notification.ticket_id)}`)
                  }
                  onOpenHistory={() => navigate('/portal/notifications')}
                />
                <UserProfileMenu
                  onOpenProfile={() => navigate('/portal/profile')}
                  onSignOut={() => void logout().catch(() => undefined)}
                />
              </nav>
            </div>
          </header>

          <main
            id="portal-main"
            tabIndex={-1}
            className="mx-auto flex w-full max-w-[60rem] flex-1 flex-col gap-5 px-6 py-8 focus:outline-none"
          >
            <div className="space-y-1">
              <h1
                id="portal-heading"
                tabIndex={-1}
                className="text-[1.625rem] leading-[1.3077] font-bold tracking-tight text-foreground"
              >
                Requester Portal
              </h1>
              <p className="text-[0.9375rem] leading-relaxed text-muted-foreground">
                Submit and track your inquiries and service requests.
              </p>
            </div>

            <Routes>
              <Route
                index
                element={
                  <PortalTicketList
                    tickets={tickets}
                    schema={schema}
                    loading={loading}
                    error={listError}
                    onSelectTicket={(ticketId) =>
                      navigate(`/portal/tickets/${encodeURIComponent(ticketId)}`)
                    }
                    onNewTicket={() => navigate('/portal/new')}
                    onRetry={loadTickets}
                    currentUserId={currentUserId}
                  />
                }
              />
              <Route
                path="new"
                element={
                  <PortalCreateTicket
                    schema={schema}
                    onCreated={handleCreated}
                    onCancel={() => navigate('/portal')}
                  />
                }
              />
              <Route
                path="tickets/:ticketId"
                element={
                  <PortalTicketDetailRoute
                    schema={schema}
                    onBack={handleBackToList}
                    onTicketUpdated={handleTicketUpdated}
                    currentUserId={currentUserId}
                  />
                }
              />
              <Route
                path="notifications"
                element={
                  <NotificationHistoryView
                    workspaceKey="portal"
                    allowedTypes={PORTAL_NOTIFICATION_TYPES}
                    backLabel="Back to My Tickets"
                    onBack={handleBackToList}
                    onOpenPreferences={() => navigate('/portal/profile')}
                    onOpenTicket={(notification) =>
                      navigate(`/portal/tickets/${encodeURIComponent(notification.ticket_id)}`)
                    }
                  />
                }
              />
              <Route
                path="profile"
                element={
                  <ProfileView
                    workspaceKey="portal"
                    backLabel="Back to My Tickets"
                    onBack={handleBackToList}
                  />
                }
              />
              <Route path="*" element={<Navigate to="/portal" replace />} />
            </Routes>
          </main>
        </div>
      </TooltipProvider>
    </NotificationsProvider>
  );
}
