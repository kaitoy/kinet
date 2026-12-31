import { Loader2 } from 'lucide-react';
import { Suspense, lazy, type ReactNode } from 'react';
import { Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { KineticLogoMark } from '@/shared/DesignPrimitives';
import { useWorkspaceTheme } from '@/shared/theme';
import {
  canOpenWorkbench,
  isWorkbenchRole,
  type TenantSummary,
  type UserRole,
} from '@/shared/types';
import { AuthProvider, useAuth } from './auth/AuthContext';
import LoginPage from './auth/LoginPage';
import OAuthAuthorizePage from './auth/OAuthAuthorizePage';
import SignupPage from './auth/SignupPage';
import SignupVerifyPage from './auth/SignupVerifyPage';
import VerifyEmailPage from './auth/VerifyEmailPage';

const OpsApp = lazy(() => import('./ops/OpsApp'));
const PlatformApp = lazy(() => import('./platform/PlatformApp'));
const PortalApp = lazy(() => import('./portal/PortalApp'));

function homeRouteForRole(role: UserRole): string {
  if (role === 'super_admin') {
    return '/platform';
  }
  return isWorkbenchRole(role) ? '/ops' : '/portal';
}

/** Consent page that MCP clients open; every role may be sent back to it after signing in. */
const CONSENT_PATH = '/oauth/authorize';

const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f]/;
const SAFE_ORIGIN = 'http://local.invalid';

function hasUnsafePathSegment(pathname: string): boolean {
  for (const segment of pathname.split('/')) {
    if (segment === '.' || segment === '..') {
      return true;
    }
    let decoded: string;
    try {
      decoded = decodeURIComponent(segment);
    } catch {
      return true;
    }
    if (
      decoded === '.' ||
      decoded === '..' ||
      decoded.includes('/') ||
      decoded.includes('\\') ||
      CONTROL_CHAR_RE.test(decoded)
    ) {
      return true;
    }
  }
  return false;
}

/**
 * Validates a post-login redirect location captured in `location.state.from` and returns it
 * only when it is a safe, relative, normalized, same-workspace path matching `role`, or the consent
 * page for connecting an app; otherwise returns the role's default home route (`/platform`, `/ops`,
 * or `/portal`).
 */
export function resolveSafePostLoginRoute(from: unknown, role: UserRole): string {
  const fallback = homeRouteForRole(role);
  if (!from || typeof from !== 'object' || Array.isArray(from)) {
    return fallback;
  }

  const candidate = from as { pathname?: unknown; search?: unknown; hash?: unknown };
  if (typeof candidate.pathname !== 'string') {
    return fallback;
  }

  const { pathname } = candidate;
  const search = typeof candidate.search === 'string' ? candidate.search : '';
  const hash = typeof candidate.hash === 'string' ? candidate.hash : '';

  if (
    !pathname.startsWith('/') ||
    pathname.startsWith('//') ||
    pathname.includes('\\') ||
    CONTROL_CHAR_RE.test(pathname) ||
    CONTROL_CHAR_RE.test(search) ||
    CONTROL_CHAR_RE.test(hash) ||
    (search.length > 0 && !search.startsWith('?')) ||
    (hash.length > 0 && !hash.startsWith('#')) ||
    hasUnsafePathSegment(pathname)
  ) {
    return fallback;
  }

  const allowedPrefix = pathname === CONSENT_PATH ? CONSENT_PATH : fallback;
  if (pathname !== allowedPrefix && !pathname.startsWith(`${allowedPrefix}/`)) {
    return fallback;
  }

  let resolved: URL;
  try {
    resolved = new URL(`${pathname}${search}${hash}`, SAFE_ORIGIN);
  } catch {
    return fallback;
  }

  if (
    resolved.origin !== SAFE_ORIGIN ||
    (resolved.pathname !== allowedPrefix && !resolved.pathname.startsWith(`${allowedPrefix}/`))
  ) {
    return fallback;
  }

  return `${resolved.pathname}${resolved.search}${resolved.hash}`;
}

function SessionLoading({ label }: { label: string }) {
  useWorkspaceTheme('portal');

  return (
    <main
      className="flex min-h-dvh flex-col items-center justify-center gap-3 bg-background p-6 text-center text-foreground"
      data-workspace="portal"
    >
      <div className="inline-flex items-center gap-2">
        <KineticLogoMark size={28} />
        <h1 className="font-sans text-xl font-bold tracking-tight text-foreground">kinet</h1>
      </div>
      <div
        role="status"
        aria-label={label}
        className="inline-flex items-center gap-2 text-sm text-muted-foreground"
      >
        <Loader2 className="size-4 animate-spin text-primary" aria-hidden="true" focusable="false" />
        <span>{label}...</span>
      </div>
    </main>
  );
}

function RequireRole({
  allows,
  children,
}: {
  allows: (role: UserRole, tenant: TenantSummary | null) => boolean;
  children: ReactNode;
}) {
  const { user, tenant, loading } = useAuth();
  const location = useLocation();

  if (loading) {
    return <SessionLoading label="Checking session" />;
  }

  if (!user) {
    return <Navigate to="/login" replace state={{ from: location }} />;
  }

  if (!allows(user.role, tenant)) {
    return <Navigate to={homeRouteForRole(user.role)} replace />;
  }

  return <Suspense fallback={<SessionLoading label="Loading workspace" />}>{children}</Suspense>;
}

/** Shows a page for visitors, sending signed-in users to where they were heading. */
function PublicRoute({ children }: { children: ReactNode }) {
  const { user, loading } = useAuth();
  const location = useLocation();

  if (loading) {
    return <SessionLoading label="Checking session" />;
  }

  if (user) {
    const from = (location.state as { from?: unknown } | null)?.from;
    return <Navigate to={resolveSafePostLoginRoute(from, user.role)} replace />;
  }

  return children;
}

function HomeRedirect() {
  const { user, loading } = useAuth();

  if (loading) {
    return <SessionLoading label="Checking session" />;
  }

  if (!user) {
    return <Navigate to="/login" replace />;
  }

  return <Navigate to={homeRouteForRole(user.role)} replace />;
}

/**
 * Top-level route definitions enforcing role-based workspace isolation
 * between Operator Workbench (`/ops/*`), Requester Portal (`/portal/*`), and the super admins'
 * Platform Administration (`/platform/*`). A super admin enters `/ops` only with a tenant selected.
 */
export function AppRoutes() {
  return (
    <Routes>
      <Route
        path="/login"
        element={
          <PublicRoute>
            <LoginPage />
          </PublicRoute>
        }
      />
      {/* Open to signed-in users too: a sign-up link's page sends them here to start over. */}
      <Route path="/signup" element={<SignupPage />} />
      <Route path="/signup/verify" element={<SignupVerifyPage />} />
      <Route path="/verify-email" element={<VerifyEmailPage />} />
      <Route
        path={CONSENT_PATH}
        element={
          <RequireRole allows={() => true}>
            <OAuthAuthorizePage />
          </RequireRole>
        }
      />
      <Route
        path="/ops/*"
        element={
          <RequireRole allows={canOpenWorkbench}>
            <OpsApp />
          </RequireRole>
        }
      />
      <Route
        path="/platform/*"
        element={
          <RequireRole allows={(role) => role === 'super_admin'}>
            <PlatformApp />
          </RequireRole>
        }
      />
      <Route
        path="/portal/*"
        element={
          <RequireRole allows={(role) => role === 'requester'}>
            <PortalApp />
          </RequireRole>
        }
      />
      <Route path="/" element={<HomeRedirect />} />
      <Route path="*" element={<HomeRedirect />} />
    </Routes>
  );
}

/**
 * Root application component wrapping {@link AppRoutes} in {@link AuthProvider}.
 */
export default function App() {
  return (
    <AuthProvider>
      <AppRoutes />
    </AuthProvider>
  );
}
