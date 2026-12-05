import { Suspense, lazy, type ReactNode } from 'react';
import { Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { AuthProvider, useAuth } from './auth/AuthContext';
import LoginPage from './auth/LoginPage';
import type { UserRole } from './shared/types';

const OpsApp = lazy(() => import('./ops/OpsApp'));
const PortalApp = lazy(() => import('./portal/PortalApp'));

function homeRouteForRole(role: UserRole): string {
  return role === 'operator' ? '/ops' : '/portal';
}

function SessionLoading({ label }: { label: string }) {
  return (
    <main className="loading-shell">
      <h1>kinet</h1>
      <progress aria-label={label} />
      <p>{label}...</p>
    </main>
  );
}

function RequireRole({
  allowedRole,
  children,
}: {
  allowedRole: UserRole;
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

  if (user.role !== allowedRole) {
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

export function AppRoutes() {
  return (
    <Routes>
      <Route path="/login" element={<PublicLoginRoute />} />
      <Route
        path="/ops/*"
        element={
          <RequireRole allowedRole="operator">
            <OpsApp />
          </RequireRole>
        }
      />
      <Route
        path="/portal/*"
        element={
          <RequireRole allowedRole="requester">
            <PortalApp />
          </RequireRole>
        }
      />
      <Route path="/" element={<HomeRedirect />} />
      <Route path="*" element={<HomeRedirect />} />
    </Routes>
  );
}

export default function App() {
  return (
    <AuthProvider>
      <AppRoutes />
    </AuthProvider>
  );
}
