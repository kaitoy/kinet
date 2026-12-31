import { ClipboardCheck } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import { Navigate, Route, Routes, useNavigate, useParams } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import { Button } from '@/components/ui/button';
import { TooltipProvider } from '@/components/ui/tooltip';
import { KineticLogoMark, RoleBadge } from '@/shared/DesignPrimitives';
import { ProfileView } from '@/shared/ProfileView';
import { SessionBanner } from '@/shared/SessionBanner';
import { UserProfileMenu } from '@/shared/UserProfileMenu';
import { apiFetch } from '@/shared/api';
import { getNotificationPreferences } from '@/shared/notifications/api';
import { NotificationBell } from '@/shared/notifications/NotificationBell';
import { NotificationHistoryView } from '@/shared/notifications/NotificationHistoryView';
import { NotificationsProvider } from '@/shared/notifications/NotificationsContext';
import { useWorkspaceTheme } from '@/shared/theme';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import {
  NOTIFICATION_TYPES,
  type NotificationType,
  type PortalTicketRecord,
  type TicketSchemaBundle,
} from '@/shared/types';
import { PortalApprovals } from './PortalApprovals';
import { PortalCreateTicket } from './PortalCreateTicket';
import { PortalTicketDetail } from './PortalTicketDetail';
import { PortalTicketList } from './PortalTicketList';
import { usePortalPage } from './usePortalPage';

function PortalNotificationsRoute({ onBack }: { onBack: () => void }) {
  const navigate = useNavigate();
  // Offers every type until the API tells which ones the user's role may receive.
  const [allowedTypes, setAllowedTypes] =
    useState<readonly NotificationType[]>(NOTIFICATION_TYPES);

  useEffect(() => {
    const controller = new AbortController();
    void getNotificationPreferences(controller.signal)
      .then(({ items }) => {
        if (!controller.signal.aborted) {
          setAllowedTypes(items.map((item) => item.notification_type));
        }
      })
      .catch(() => {
        // The filter keeps offering every type.
      });
    return () => {
      controller.abort();
    };
  }, []);

  return (
    <NotificationHistoryView
      workspaceKey="portal"
      allowedTypes={allowedTypes}
      backLabel="Back to My Tickets"
      onBack={onBack}
      onOpenPreferences={() => navigate('/portal/profile')}
      onOpenTicket={(notification) => navigate(notification.path)}
    />
  );
}

function PortalTicketDetailRoute({
  schema,
  onBack,
  onTicketUpdated,
  currentUserId,
}: {
  schema: TicketSchemaBundle;
  onBack: () => void;
  onTicketUpdated: (ticket: PortalTicketRecord) => void;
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
  const {
    page,
    setPage,
    loading,
    error: listError,
    load: loadTickets,
    reload: reloadTickets,
  } = usePortalPage<PortalTicketRecord>('/api/v1/portal/tickets', 'Unable to load your tickets.');
  const [schema, setSchema] = useState<TicketSchemaBundle>(DEFAULT_TICKET_SCHEMA);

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

  const handleCreated = useCallback(
    (created: PortalTicketRecord) => {
      // The new ticket is the first one of the first page.
      loadTickets(0);
      navigate(`/portal/tickets/${encodeURIComponent(created.id)}`);
    },
    [loadTickets, navigate],
  );

  const handleTicketUpdated = useCallback((updated: PortalTicketRecord) => {
    setPage(
      (prev) =>
        prev && {
          ...prev,
          items: prev.items.map((item) => (item.id === updated.id ? updated : item)),
        },
    );
  }, [setPage]);

  const handleBackToList = useCallback(() => {
    navigate('/portal');
    reloadTickets();
  }, [navigate, reloadTickets]);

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
                <Button type="button" variant="outline" onClick={() => navigate('/portal/approvals')}>
                  <ClipboardCheck className="size-4" aria-hidden="true" focusable="false" />
                  <span>My Approvals</span>
                </Button>
                <NotificationBell
                  onOpenTicket={(notification) => navigate(notification.path)}
                  onOpenHistory={() => navigate('/portal/notifications')}
                />
                <UserProfileMenu
                  onOpenProfile={() => navigate('/portal/profile')}
                  onSignOut={() =>
                    void logout().catch(() => {
                      // AuthContext keeps pendingLogout persisted and surfaces a retryable warning on /login.
                    })
                  }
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
                    page={page}
                    schema={schema}
                    loading={loading}
                    error={listError}
                    onSelectTicket={(ticketId) =>
                      navigate(`/portal/tickets/${encodeURIComponent(ticketId)}`)
                    }
                    onNewTicket={() => navigate('/portal/new')}
                    onRetry={reloadTickets}
                    onOffsetChange={loadTickets}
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
              <Route path="approvals" element={<PortalApprovals onBack={handleBackToList} />} />
              <Route
                path="notifications"
                element={<PortalNotificationsRoute onBack={handleBackToList} />}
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
