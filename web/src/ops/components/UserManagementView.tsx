import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { apiFetch } from '../../shared/api';
import {
  USER_ROLES,
  USER_ROLE_LABELS,
  type ManagedUserRecord,
  type UserListResponse,
  type UserRole,
} from '../../shared/types';
import { formatTimestamp } from '../ticketFieldMeta';
import {
  CreateUserDialog,
  EditUserDialog,
  ResetPasswordDialog,
  ToggleUserActiveDialog,
} from './UserManagementDialogs';

const PAGE_SIZE = 25;

interface UserFilterState {
  q: string;
  role: UserRole | '';
  isActive: '' | 'true' | 'false';
}

const INITIAL_FILTERS: UserFilterState = {
  q: '',
  role: '',
  isActive: '',
};

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

function hasFilterValues(filters: UserFilterState): boolean {
  return Boolean(filters.q.trim() || filters.role || filters.isActive !== '');
}

/** Props for {@link UserManagementView}. */
export interface UserManagementViewProps {
  /** Signed-in administrator's user ID used to highlight `(You)` and detect self-revocation. */
  currentUserId: string;
  /** Optional callback to return to the active ticket queue. */
  onBackToActive?: () => void;
  /** Called immediately when an action revokes the signed-in administrator's own session. */
  onSelfSessionRevoked?: () => void;
}

/**
 * Admin-only Operator Workbench view for searching, filtering, paginating,
 * creating, editing, activating/deactivating, and resetting passwords for local users.
 */
export function UserManagementView({
  currentUserId,
  onBackToActive,
  onSelfSessionRevoked,
}: UserManagementViewProps) {
  const idPrefix = useId();
  const tableCaptionId = useId();

  const [draftFilters, setDraftFilters] = useState<UserFilterState>(INITIAL_FILTERS);
  const [submittedFilters, setSubmittedFilters] = useState<UserFilterState>(INITIAL_FILTERS);
  const [offset, setOffset] = useState(0);

  const [users, setUsers] = useState<ManagedUserRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const [createOpen, setCreateOpen] = useState(false);
  const [editingUser, setEditingUser] = useState<ManagedUserRecord | null>(null);
  const [togglingUser, setTogglingUser] = useState<ManagedUserRecord | null>(null);
  const [resettingUser, setResettingUser] = useState<ManagedUserRecord | null>(null);

  const abortRef = useRef<AbortController | null>(null);
  const requestSeqRef = useRef(0);
  const lastRequestedOffsetRef = useRef(0);

  const fetchUsers = useCallback(async (filters: UserFilterState, targetOffset: number) => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const requestSeq = ++requestSeqRef.current;
    lastRequestedOffsetRef.current = targetOffset;

    setLoading(true);
    setLoadError(null);

    try {
      const params = new URLSearchParams();
      const trimmedQuery = filters.q.trim();
      if (trimmedQuery) {
        params.set('q', trimmedQuery);
      }
      if (filters.role) {
        params.set('role', filters.role);
      }
      if (filters.isActive !== '') {
        params.set('is_active', filters.isActive);
      }
      params.set('limit', String(PAGE_SIZE));
      params.set('offset', String(targetOffset));

      const data = await apiFetch<UserListResponse>(`/api/v1/users?${params.toString()}`, {
        signal: controller.signal,
      });

      if (controller.signal.aborted || requestSeq !== requestSeqRef.current) {
        return;
      }

      if (data.items.length === 0 && targetOffset > 0 && data.total > 0) {
        const clampedOffset = Math.floor((data.total - 1) / PAGE_SIZE) * PAGE_SIZE;
        if (clampedOffset !== targetOffset) {
          void fetchUsers(filters, clampedOffset);
          return;
        }
      }

      setUsers(data.items);
      setTotal(data.total);
      setOffset(data.offset);
    } catch (error) {
      if (controller.signal.aborted || requestSeq !== requestSeqRef.current || isAbortError(error)) {
        return;
      }
      setLoadError(error instanceof Error ? error.message : 'Failed to load user accounts.');
    } finally {
      if (!controller.signal.aborted && requestSeq === requestSeqRef.current) {
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    void fetchUsers(INITIAL_FILTERS, 0);
    return () => {
      abortRef.current?.abort();
    };
  }, [fetchUsers]);

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const nextSubmitted = { ...draftFilters };
    setSubmittedFilters(nextSubmitted);
    void fetchUsers(nextSubmitted, 0);
  }

  function handleResetFilters() {
    setDraftFilters(INITIAL_FILTERS);
    setSubmittedFilters(INITIAL_FILTERS);
    void fetchUsers(INITIAL_FILTERS, 0);
  }

  const canReset = hasFilterValues(draftFilters) || hasFilterValues(submittedFilters);
  const startNum = users.length === 0 ? 0 : offset + 1;
  const endNum = users.length === 0 ? 0 : Math.min(total, offset + users.length);
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <section className="ops-users-view" aria-label="User Management">
      <div className="ops-users-toolbar">
        <div className="ops-users-heading-row">
          <div className="ops-inline-actions">
            <h2>User Management</h2>
            <span className="ops-list-count-meta">
              {total} {total === 1 ? 'user' : 'users'}
            </span>
          </div>

          <div className="ops-inline-actions">
            {onBackToActive && (
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                onClick={onBackToActive}
              >
                Back to Tickets
              </button>
            )}
            <button
              type="button"
              className="btn btn-primary ops-btn-compact"
              onClick={() => setCreateOpen(true)}
            >
              New User
            </button>
          </div>
        </div>

        <form
          role="search"
          aria-label="Filter users"
          className="ops-users-filters"
          onSubmit={handleSearchSubmit}
        >
          <div className="ops-field">
            <label htmlFor={`${idPrefix}-q`} className="ops-field-label">
              Search
            </label>
            <input
              id={`${idPrefix}-q`}
              name="q"
              type="search"
              className="ops-input ops-input-compact"
              placeholder="Search by name or email..."
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              value={draftFilters.q}
              onChange={(event) =>
                setDraftFilters((prev) => ({ ...prev, q: event.target.value }))
              }
            />
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-role`} className="ops-field-label">
              Role
            </label>
            <select
              id={`${idPrefix}-role`}
              name="role"
              className="ops-input ops-input-compact"
              value={draftFilters.role}
              onChange={(event) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  role: event.target.value as UserRole | '',
                }))
              }
            >
              <option value="">All roles</option>
              {USER_ROLES.map((role) => (
                <option key={role} value={role}>
                  {USER_ROLE_LABELS[role]}
                </option>
              ))}
            </select>
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-status`} className="ops-field-label">
              Status
            </label>
            <select
              id={`${idPrefix}-status`}
              name="is_active"
              className="ops-input ops-input-compact"
              value={draftFilters.isActive}
              onChange={(event) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  isActive: event.target.value as '' | 'true' | 'false',
                }))
              }
            >
              <option value="">All statuses</option>
              <option value="true">Active</option>
              <option value="false">Inactive</option>
            </select>
          </div>

          <div className="ops-users-filter-actions">
            <button type="submit" className="btn btn-primary ops-btn-compact" aria-busy={loading}>
              Search
            </button>
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact"
              disabled={!canReset || loading}
              onClick={handleResetFilters}
            >
              Reset filters
            </button>
          </div>
        </form>
      </div>

      {statusMessage && (
        <div role="status" aria-live="polite" className="ops-status-banner">
          <span>{statusMessage}</span>
          <button
            type="button"
            className="btn btn-secondary ops-btn-compact"
            onClick={() => setStatusMessage(null)}
          >
            Dismiss
          </button>
        </div>
      )}

      {loadError && (
        <div role="alert" className="form-alert ops-users-alert">
          <span>{loadError}</span>
          <button
            type="button"
            className="btn btn-secondary ops-btn-compact"
            onClick={() => void fetchUsers(submittedFilters, lastRequestedOffsetRef.current)}
          >
            Retry
          </button>
        </div>
      )}

      <div className="ops-users-table-card">
        {loading && users.length === 0 ? (
          <div className="ops-empty-state" aria-busy="true">
            <progress aria-label="Loading users" />
            <p>Loading user accounts...</p>
          </div>
        ) : users.length === 0 ? (
          <div className="ops-empty-state">
            <p>No users match the current filters.</p>
          </div>
        ) : (
          <div
            tabIndex={0}
            role="region"
            aria-labelledby={tableCaptionId}
            className="ops-users-table-wrap"
          >
            <table className="ops-users-table">
              <caption id={tableCaptionId} className="visually-hidden">
                User accounts
              </caption>
              <thead>
                <tr>
                  <th scope="col">Display Name</th>
                  <th scope="col">Email</th>
                  <th scope="col">Role</th>
                  <th scope="col">Status</th>
                  <th scope="col">Created</th>
                  <th scope="col">Updated</th>
                  <th scope="col">Actions</th>
                </tr>
              </thead>
              <tbody>
                {users.map((entry) => {
                  const isSelf = entry.id === currentUserId;
                  return (
                    <tr key={entry.id}>
                      <th scope="row" data-label="Display Name">
                        <span className="ops-users-name-cell">
                          <span>{entry.display_name}</span>
                          {isSelf && <span className="ops-badge ops-self-badge">(You)</span>}
                        </span>
                      </th>
                      <td data-label="Email" className="ops-users-email">
                        {entry.email}
                      </td>
                      <td data-label="Role">
                        <span className={`ops-badge ops-role-badge-${entry.role}`}>
                          {USER_ROLE_LABELS[entry.role]}
                        </span>
                      </td>
                      <td data-label="Status">
                        <span
                          className={`ops-badge ${
                            entry.is_active
                              ? 'ops-status-badge-active'
                              : 'ops-status-badge-inactive'
                          }`}
                        >
                          {entry.is_active ? 'Active' : 'Inactive'}
                        </span>
                      </td>
                      <td data-label="Created">
                        <time
                          dateTime={entry.created_at}
                          title={formatTimestamp(entry.created_at)}
                        >
                          {formatTimestamp(entry.created_at)}
                        </time>
                      </td>
                      <td data-label="Updated">
                        <time
                          dateTime={entry.updated_at}
                          title={formatTimestamp(entry.updated_at)}
                        >
                          {formatTimestamp(entry.updated_at)}
                        </time>
                      </td>
                      <td data-label="Actions">
                        <div className="ops-users-actions">
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            aria-label={`Edit ${entry.display_name}`}
                            onClick={() => setEditingUser(entry)}
                          >
                            Edit
                          </button>
                          <button
                            type="button"
                            className="btn btn-secondary ops-btn-compact"
                            aria-label={`Reset Password for ${entry.display_name}`}
                            onClick={() => setResettingUser(entry)}
                          >
                            Reset Password
                          </button>
                          <button
                            type="button"
                            className={`btn btn-secondary ops-btn-compact${
                              entry.is_active ? ' ops-btn-danger-outline' : ''
                            }`}
                            aria-label={`${
                              entry.is_active ? 'Deactivate' : 'Activate'
                            } ${entry.display_name}`}
                            onClick={() => setTogglingUser(entry)}
                          >
                            {entry.is_active ? 'Deactivate' : 'Activate'}
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}

        {(users.length > 0 || total > 0) && (
          <div className="ops-users-pagination">
            <span>
              Showing {startNum}–{endNum} of {total}
            </span>
            <div className="ops-inline-actions">
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={!hasPrev || loading}
                onClick={() =>
                  void fetchUsers(submittedFilters, Math.max(0, offset - PAGE_SIZE))
                }
              >
                Previous
              </button>
              <button
                type="button"
                className="btn btn-secondary ops-btn-compact"
                disabled={!hasNext || loading}
                onClick={() => void fetchUsers(submittedFilters, offset + PAGE_SIZE)}
              >
                Next
              </button>
            </div>
          </div>
        )}
      </div>

      <CreateUserDialog
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        onCreated={(created) => {
          setStatusMessage(`Created user ${created.display_name} (${created.email}).`);
          void fetchUsers(submittedFilters, 0);
        }}
      />

      <EditUserDialog
        open={editingUser !== null}
        user={editingUser}
        currentUserId={currentUserId}
        onClose={() => setEditingUser(null)}
        onUpdated={(updated, sessionRevokedForSelf) => {
          if (sessionRevokedForSelf) {
            onSelfSessionRevoked?.();
            return;
          }
          setStatusMessage(`Updated user ${updated.display_name} (${updated.email}).`);
          void fetchUsers(submittedFilters, offset);
        }}
      />

      <ToggleUserActiveDialog
        open={togglingUser !== null}
        user={togglingUser}
        currentUserId={currentUserId}
        onClose={() => setTogglingUser(null)}
        onUpdated={(updated, sessionRevokedForSelf) => {
          if (sessionRevokedForSelf) {
            onSelfSessionRevoked?.();
            return;
          }
          setStatusMessage(
            `${updated.is_active ? 'Activated' : 'Deactivated'} user ${updated.display_name} (${updated.email}).`,
          );
          void fetchUsers(submittedFilters, offset);
        }}
      />

      <ResetPasswordDialog
        open={resettingUser !== null}
        user={resettingUser}
        currentUserId={currentUserId}
        onClose={() => setResettingUser(null)}
        onResetComplete={(targetUser, sessionRevokedForSelf) => {
          if (sessionRevokedForSelf) {
            onSelfSessionRevoked?.();
            return;
          }
          setStatusMessage(
            `Password reset for ${targetUser.display_name} (${targetUser.email}). Active sessions have been revoked.`,
          );
          void fetchUsers(submittedFilters, offset);
        }}
      />
    </section>
  );
}
