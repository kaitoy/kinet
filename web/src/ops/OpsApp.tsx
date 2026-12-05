import { useEffect } from 'react';
import { useAuth } from '../auth/AuthContext';
import { TICKET_KEY_PREFIXES, TICKET_TYPES, TICKET_TYPE_LABELS } from '../shared/types';

export default function OpsApp() {
  const { user, logout } = useAuth();

  useEffect(() => {
    document.title = 'Operator Workbench | kinet';
  }, []);

  return (
    <div className="app-shell">
      <a href="#ops-heading" className="skip-link visually-hidden">
        Skip to main content
      </a>
      <header className="app-header">
        <div className="app-header-brand">
          <span>kinet</span>
          <span className="role-badge">{user?.role ?? 'operator'}</span>
        </div>
        <nav aria-label="Operator workspace" className="app-header-nav">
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
      <main id="ops-main" className="app-main">
        <section className="shell-panel" aria-labelledby="ops-heading">
          <h1 id="ops-heading" tabIndex={-1}>
            Operator Workbench
          </h1>
          <p>
            Authenticated operator workspace shell ready for local-first sync and ticket
            management across all six ITSM ticket classifications.
          </p>
          <ul className="shell-list">
            {TICKET_TYPES.map((type) => (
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
