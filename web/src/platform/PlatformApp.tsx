import { useEffect } from 'react';
import { Link, NavLink, Navigate, Route, Routes, useNavigate } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import { Button } from '@/components/ui/button';
import { TooltipProvider } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { KineticLogoMark } from '@/shared/DesignPrimitives';
import { ProfileView } from '@/shared/ProfileView';
import { TenantSwitcher } from '@/shared/TenantSwitcher';
import { UserProfileMenu } from '@/shared/UserProfileMenu';
import { useWorkspaceTheme } from '@/shared/theme';
import { CaptchaSettingsView } from './CaptchaSettingsView';
import { ImpersonationsView } from './ImpersonationsView';
import { SmtpSettingsView } from './SmtpSettingsView';
import { TenantDetailView } from './TenantDetailView';
import { TenantsView } from './TenantsView';

const SECTIONS = [
  { to: '/platform/tenants', label: 'Tenants' },
  { to: '/platform/impersonations', label: 'Impersonation History' },
  { to: '/platform/email', label: 'Email Delivery' },
  { to: '/platform/captcha', label: 'Sign-up CAPTCHA' },
];

/**
 * Root of Platform Administration, the super admins' own workspace: tenants, impersonation, and
 * outbound email. REST-only like the Requester Portal, with no PowerSync or WASM.
 */
export default function PlatformApp() {
  useWorkspaceTheme('ops');
  const { tenant, logout } = useAuth();
  const navigate = useNavigate();

  useEffect(() => {
    document.title = 'Platform Administration | kinet';
  }, []);

  return (
    <TooltipProvider>
      <div
        className="flex min-h-dvh flex-col bg-background text-foreground"
        data-workspace="ops"
      >
        <a
          href="#platform-main"
          className="skip-link sr-only focus:not-sr-only focus:fixed focus:top-3 focus:start-3 focus:z-[100] focus:rounded-[var(--radius-control)] focus:bg-primary focus:px-4 focus:py-2.5 focus:font-semibold focus:text-primary-foreground focus:no-underline"
        >
          Skip to main content
        </a>

        <header className="border-b border-border bg-card px-4 py-2">
          <div className="mx-auto flex w-full max-w-[72rem] flex-wrap items-center justify-between gap-x-4 gap-y-2">
            <div className="flex items-center gap-2.5">
              <KineticLogoMark size={22} />
              <h1 className="text-[1.0625rem] leading-[1.2941] font-bold tracking-[-0.01em] text-foreground">
                Platform Administration
              </h1>
            </div>
            <nav aria-label="Platform administration" className="flex flex-wrap gap-1">
              {SECTIONS.map((section) => (
                <NavLink
                  key={section.to}
                  to={section.to}
                  className={({ isActive }) =>
                    cn(
                      'rounded-[var(--radius-control)] px-3 py-1.5 text-[0.8125rem] font-medium no-underline focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:outline-none',
                      isActive
                        ? 'bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]'
                        : 'text-muted-foreground hover:bg-muted hover:text-foreground',
                    )
                  }
                >
                  {section.label}
                </NavLink>
              ))}
            </nav>
            <div className="flex items-center gap-2">
              <TenantSwitcher />
              {/* The menu cannot reopen the tenant it already shows. */}
              {tenant && (
                <Button asChild variant="outline" size="compact">
                  <Link to="/ops">Open workbench</Link>
                </Button>
              )}
              <UserProfileMenu
                compact
                onOpenProfile={() => navigate('/platform/profile')}
                onSignOut={() =>
                  void logout().catch(() => {
                    // AuthContext keeps pendingLogout persisted and surfaces a retryable warning on /login.
                  })
                }
              />
            </div>
          </div>
        </header>

        <main
          id="platform-main"
          tabIndex={-1}
          className="mx-auto w-full max-w-[72rem] flex-1 p-4 focus:outline-none"
        >
          <Routes>
            <Route path="tenants" element={<TenantsView />} />
            <Route path="tenants/:tenantId" element={<TenantDetailView />} />
            <Route path="impersonations" element={<ImpersonationsView />} />
            <Route path="email" element={<SmtpSettingsView />} />
            <Route path="captcha" element={<CaptchaSettingsView />} />
            <Route
              path="profile"
              element={
                <ProfileView
                  workspaceKey="ops"
                  backLabel="Back to Tenants"
                  onBack={() => navigate('/platform/tenants')}
                />
              }
            />
            <Route path="*" element={<Navigate to="/platform/tenants" replace />} />
          </Routes>
        </main>
      </div>
    </TooltipProvider>
  );
}
