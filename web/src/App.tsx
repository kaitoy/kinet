import { Suspense, lazy, type ReactNode } from 'react';
import { Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { AuthProvider, useAuth } from './auth/AuthContext';
import LoginPage from './auth/LoginPage';
import { KineticLogoMark } from './shared/DesignPrimitives';
import { isWorkbenchRole, type UserRole } from './shared/types';

const OpsApp = lazy(() => import('./ops/OpsApp'));
const PortalApp = lazy(() => import('./portal/PortalApp'));

function homeRouteForRole(role: UserRole): string {
  return isWorkbenchRole(role) ? '/ops' : '/portal';
}

function SessionLoading({ label }: { label: string }) {
  return (
    <main className="loading-shell" data-workspace="portal">
      <div className="loading-shell-brand">
        <KineticLogoMark size={28} />
        <h1 className="kinet-wordmark">kinet</h1>
      </div>
      <progress aria-label={label} />
      <p>{label}...</p>
    </main>
  );
}

function RequireRole({
  allowedRoles,
  children,
}: {
  allowedRoles: readonly UserRole[];
  children: ReactNode;
}) {
  const { user, loading } = useAuth();
  const location = useLocation();

  if (loading) {
    return <SessionLoading label="Checking session" />;
  }

  if (!user) {
    return <Navigate to="/login" replace state={{ from: location }} />;
  }

  if (!allowedRoles.includes(user.role)) {
    return <Navigate to={homeRouteForRole(user.role)} replace />;
  }

  return <Suspense fallback={<SessionLoading label="Loading workspace" />}>{children}</Suspense>;
}

function PublicLoginRoute() {
  const { user, loading } = useAuth();

  if (loading) {
    return <SessionLoading label="Checking session" />;
  }

  if (user) {
    return <Navigate to={homeRouteForRole(user.role)} replace />;
  }

  return <LoginPage />;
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
 * between Operator Workbench (`/ops/*`) and Requester Portal (`/portal/*`).
 */
export function AppRoutes() {
  return (
    <Routes>
      <Route path="/login" element={<PublicLoginRoute />} />
      <Route
        path="/ops/*"
        element={
          <RequireRole allowedRoles={['admin', 'operator']}>
            <OpsApp />
          </RequireRole>
        }
      />
      <Route
        path="/portal/*"
        element={
          <RequireRole allowedRoles={['requester']}>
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
