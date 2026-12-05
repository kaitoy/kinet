import { useEffect } from 'react';
import { useAuth } from '../auth/AuthContext';
import { TICKET_KEY_PREFIXES, TICKET_TYPE_LABELS } from '../shared/types';

const PORTAL_TICKET_TYPES = ['inquiry', 'request'] as const;

export default function PortalApp() {
  const { user, logout } = useAuth();

  useEffect(() => {
    document.title = 'Requester Portal | kinet';
  }, []);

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
      <main id="portal-main" className="app-main">
        <section className="shell-panel" aria-labelledby="portal-heading">
          <h1 id="portal-heading" tabIndex={-1}>
            Requester Portal
          </h1>
          <p>
            Lightweight REST self-service portal for submitting and tracking your inquiries and
            service requests.
          </p>
          <ul className="shell-list">
            {PORTAL_TICKET_TYPES.map((type) => (
              <li key={type}>
                <strong>{TICKET_TYPE_LABELS[type]}</strong> ({TICKET_KEY_PREFIXES[type]})
              </li>
            ))}
          </ul>
        </section>
      </main>
    </div>
  );
}
