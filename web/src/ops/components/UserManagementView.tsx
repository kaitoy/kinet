import {
  AlertCircle,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  KeyRound,
  Pencil,
  Power,
  RotateCcw,
  Search,
  ShieldCheck,
  ShieldOff,
  UserPlus,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { ColumnPicker } from '@/components/ui/column-picker';
import {
  DataTable,
  type DataTableColumnDef,
  type DataTableFilterValues,
  type DataTableSort,
} from '@/components/ui/data-table';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { useColumnVisibility } from '@/lib/useColumnVisibility';
import { cn } from '@/lib/utils';
import {
  RoleBadge,
  UserStatusBadge,
  WorkspaceViewHeader,
  useDelayedPending,
} from '@/shared/DesignPrimitives';
import { UserAvatar } from '@/shared/UserAvatar';
import { apiFetch, getTenantSettings } from '@/shared/api';
import { buildListQuery } from '@/shared/listQuery';
import {
  USER_ROLES,
  USER_ROLE_LABELS,
  type ManagedUserRecord,
  type Page,
  type UserRole,
} from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import {
  CreateUserDialog,
  EditUserDialog,
  ResetPasswordDialog,
  ResetTotpDialog,
  ToggleUserActiveDialog,
} from './UserManagementDialogs';
import { EditOnly } from '../readOnly';

const PAGE_SIZE = 25;

interface UserFilterState {
  q: string;
  displayName: string;
  email: string;
  role: UserRole | '';
  isActive: '' | 'true' | 'false';
  totpEnrolled: '' | 'true' | 'false';
  sort: DataTableSort | null;
}

const INITIAL_FILTERS: UserFilterState = {
  q: '',
  displayName: '',
  email: '',
  role: '',
  isActive: '',
  totpEnrolled: '',
  sort: null,
};

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === 'AbortError';
}

function hasFilterValues(filters: UserFilterState): boolean {
  return Boolean(
    filters.q.trim() ||
      filters.displayName.trim() ||
      filters.email.trim() ||
      filters.role ||
      filters.isActive !== '' ||
      filters.totpEnrolled !== '' ||
      filters.sort,
  );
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
 * Admin-only Operator Workbench view for searching, sorting, column-filtering,
 * paginating, creating, editing, activating/deactivating, and resetting passwords
 * for local user accounts.
 */
export function UserManagementView({
  currentUserId,
  onBackToActive,
  onSelfSessionRevoked,
}: UserManagementViewProps) {
  const idPrefix = useId();

  const [draftQ, setDraftQ] = useState('');
  const [submittedFilters, setSubmittedFilters] = useState<UserFilterState>(INITIAL_FILTERS);
  const [offset, setOffset] = useState(0);

  const [users, setUsers] = useState<ManagedUserRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const showUsersLoading = useDelayedPending(loading && users.length === 0);

  const [createOpen, setCreateOpen] = useState(false);
  const [editingUser, setEditingUser] = useState<ManagedUserRecord | null>(null);
  const [togglingUser, setTogglingUser] = useState<ManagedUserRecord | null>(null);
  const [resettingUser, setResettingUser] = useState<ManagedUserRecord | null>(null);
  const [resettingTotpUser, setResettingTotpUser] = useState<ManagedUserRecord | null>(null);
  const [tenantRequireMfa, setTenantRequireMfa] = useState(false);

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
      const query = buildListQuery({
        filters: [
          ['name_or_email', 'like', filters.q],
          ['display_name', 'like', filters.displayName],
          ['email', 'like', filters.email],
          ['role', 'eq', filters.role],
          ['is_active', 'eq', filters.isActive],
          ['totp_enrolled', 'eq', filters.totpEnrolled],
        ],
        sort: filters.sort,
        limit: PAGE_SIZE,
        offset: targetOffset,
      });
      const data = await apiFetch<Page<ManagedUserRecord>>(`/api/v1/users?${query}`, {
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
      if (
        controller.signal.aborted ||
        requestSeq !== requestSeqRef.current ||
        isAbortError(error)
      ) {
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

  useEffect(() => {
    let active = true;
    void getTenantSettings()
      .then((settings) => {
        if (active) {
          setTenantRequireMfa(Boolean(settings.require_mfa));
        }
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const nextSubmitted: UserFilterState = { ...submittedFilters, q: draftQ };
    setSubmittedFilters(nextSubmitted);
    void fetchUsers(nextSubmitted, 0);
  }

  function handleResetFilters() {
    setDraftQ('');
    setSubmittedFilters(INITIAL_FILTERS);
    void fetchUsers(INITIAL_FILTERS, 0);
  }

  const applyImmediateFilters = useCallback(
    (updater: (prev: UserFilterState) => UserFilterState) => {
      setSubmittedFilters((prev) => {
        const next = updater({ ...prev, q: draftQ });
        void fetchUsers(next, 0);
        return next;
      });
    },
    [draftQ, fetchUsers],
  );

  const handleTableFilterChange = useCallback(
    (filterKey: string, value: string | string[] | undefined) => {
      const scalar = typeof value === 'string' ? value : '';
      applyImmediateFilters((prev) => {
        switch (filterKey) {
          case 'display_name':
            return { ...prev, displayName: scalar };
          case 'email':
            return { ...prev, email: scalar };
          case 'role':
            return { ...prev, role: scalar as UserRole | '' };
          case 'is_active':
            return { ...prev, isActive: scalar as '' | 'true' | 'false' };
          case 'totp_enrolled':
            return { ...prev, totpEnrolled: scalar as '' | 'true' | 'false' };
          default:
            return prev;
        }
      });
    },
    [applyImmediateFilters],
  );

  const handleSortChange = useCallback(
    (nextSort: DataTableSort | null) => {
      applyImmediateFilters((prev) => ({ ...prev, sort: nextSort }));
    },
    [applyImmediateFilters],
  );

  const allColumns = useMemo<DataTableColumnDef<ManagedUserRecord>[]>(
    () => [
      {
        id: 'display_name',
        header: 'Display Name',
        visibility: 'always',
        sortKey: 'display_name',
        filterKey: 'display_name',
        filter: { kind: 'text', placeholder: 'Filter display name...' },
        className: 'font-semibold text-foreground',
        cell: (entry) => {
          const isSelf = entry.id === currentUserId;
          return (
            <span className="flex w-full min-w-0 items-center gap-2">
              <UserAvatar
                seed={entry.id}
                userId={entry.id}
                variant={entry.avatar_style}
                avatarUpdatedAt={entry.avatar_updated_at}
                size={24}
              />
              <span className="min-w-0 truncate">{entry.display_name}</span>
              {isSelf && (
                <Badge
                  variant="outline"
                  className="shrink-0 border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] font-mono text-[0.71875rem] text-[var(--color-on-accent-soft)]"
                >
                  (You)
                </Badge>
              )}
            </span>
          );
        },
      },
      {
        id: 'email',
        header: 'Email',
        visibility: 'default',
        sortKey: 'email',
        filterKey: 'email',
        filter: { kind: 'text', placeholder: 'Filter email...' },
        className: 'font-mono text-[0.8125rem]',
        cell: (entry) => entry.email,
      },
      {
        id: 'role',
        header: 'Role',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'role',
        filterKey: 'role',
        filter: {
          kind: 'select',
          allLabel: 'All roles',
          options: USER_ROLES.map((role) => ({ value: role, label: USER_ROLE_LABELS[role] })),
        },
        cell: (entry) => <RoleBadge role={entry.role} variant="table" />,
      },
      {
        id: 'is_active',
        header: 'Status',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'is_active',
        filterKey: 'is_active',
        filter: {
          kind: 'select',
          allLabel: 'All statuses',
          options: [
            { value: 'true', label: 'Active' },
            { value: 'false', label: 'Inactive' },
          ],
        },
        cell: (entry) => <UserStatusBadge isActive={entry.is_active} />,
      },
      {
        id: 'totp_enrolled',
        header: '2FA',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'totp_enrolled',
        filterKey: 'totp_enrolled',
        filter: {
          kind: 'select',
          allLabel: 'All 2FA states',
          options: [
            { value: 'true', label: 'Enrolled' },
            { value: 'false', label: 'Not enrolled' },
          ],
        },
        cell: (entry) =>
          entry.totp_enrolled ? (
            <Badge
              variant="outline"
              className="gap-1 border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] font-mono text-[0.71875rem] leading-[1.3913] text-[var(--color-resolved-fg)] forced-colors:border-[CanvasText]"
            >
              <ShieldCheck className="size-3 shrink-0" aria-hidden="true" focusable="false" />
              <span>2FA</span>
            </Badge>
          ) : entry.totp_enabled || tenantRequireMfa ? (
            <Badge
              variant="outline"
              className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] font-mono text-[0.71875rem] leading-[1.3913] text-[var(--color-waiting-fg)] forced-colors:border-[CanvasText]"
            >
              Pending
            </Badge>
          ) : (
            <span className="text-xs text-muted-foreground">Off</span>
          ),
      },
      {
        id: 'created_at',
        header: 'Created',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'created_at',
        cell: (entry) => (
          <time
            dateTime={entry.created_at}
            title={formatTimestamp(entry.created_at)}
            className="font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums"
          >
            {formatTimestamp(entry.created_at)}
          </time>
        ),
      },
      {
        id: 'updated_at',
        header: 'Updated',
        visibility: 'default',
        noTruncate: true,
        sortKey: 'updated_at',
        cell: (entry) => (
          <time
            dateTime={entry.updated_at}
            title={formatTimestamp(entry.updated_at)}
            className="font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums"
          >
            {formatTimestamp(entry.updated_at)}
          </time>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        visibility: 'always',
        noTruncate: true,
        cell: (entry) => (
          <EditOnly>
            <div className="flex items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                size="compact"
                aria-label={`Edit ${entry.display_name}`}
                onClick={() => setEditingUser(entry)}
              >
                <Pencil className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Edit</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="compact"
                aria-label={`Reset Password for ${entry.display_name}`}
                onClick={() => setResettingUser(entry)}
              >
                <KeyRound className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Reset Password</span>
              </Button>
              {entry.totp_enrolled && (
                <Button
                  type="button"
                  variant="outline"
                  size="compact"
                  aria-label={`Reset 2FA for ${entry.display_name}`}
                  onClick={() => setResettingTotpUser(entry)}
                >
                  <ShieldOff className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>Reset 2FA</span>
                </Button>
              )}
              <Button
                type="button"
                variant="outline"
                size="compact"
                className={cn(
                  entry.is_active &&
                    'border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)]',
                )}
                aria-label={`${entry.is_active ? 'Deactivate' : 'Activate'} ${entry.display_name}`}
                onClick={() => setTogglingUser(entry)}
              >
                <Power className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>{entry.is_active ? 'Deactivate' : 'Activate'}</span>
              </Button>
            </div>
          </EditOnly>
        ),
      },
    ],
    [currentUserId, tenantRequireMfa],
  );

  const { visibleColumns, options, selected, setSelected, reset, customized } =
    useColumnVisibility('ops-users', allColumns);

  const tableFilters = useMemo<DataTableFilterValues>(
    () => ({
      display_name: submittedFilters.displayName,
      email: submittedFilters.email,
      role: submittedFilters.role,
      is_active: submittedFilters.isActive,
      totp_enrolled: submittedFilters.totpEnrolled,
    }),
    [submittedFilters],
  );

  const canReset = Boolean(draftQ.trim()) || hasFilterValues(submittedFilters);
  const startNum = users.length === 0 ? 0 : offset + 1;
  const endNum = users.length === 0 ? 0 : Math.min(total, offset + users.length);
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="User Management">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="User Management"
          count={`${total} ${total === 1 ? 'user' : 'users'}`}
          onBack={onBackToActive}
          actions={
            <EditOnly>
              <Button type="button" size="compact" onClick={() => setCreateOpen(true)}>
                <UserPlus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>New User</span>
              </Button>
            </EditOnly>
          }
        />

        <form
          role="search"
          aria-label="Filter users"
          className="flex flex-wrap items-center gap-2"
          onSubmit={handleSearchSubmit}
        >
          <div className="relative min-w-[14rem] flex-1">
            <Label htmlFor={`${idPrefix}-q`} className="sr-only">
              Search
            </Label>
            <Search
              className="pointer-events-none absolute start-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
              focusable="false"
            />
            <Input
              id={`${idPrefix}-q`}
              name="q"
              type="search"
              placeholder="Search by name or email..."
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              value={draftQ}
              onChange={(event) => setDraftQ(event.target.value)}
              className="h-8 ps-7.5 text-[0.8125rem] [@media(pointer:coarse)]:h-[var(--control-height)]"
            />
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <Button type="submit" size="compact" aria-busy={loading}>
              <Search className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Search</span>
            </Button>
            <Button
              type="button"
              variant="outline"
              size="compact"
              disabled={!canReset || loading}
              onClick={handleResetFilters}
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Reset filters</span>
            </Button>
            <ColumnPicker
              options={options}
              value={selected}
              onChange={setSelected}
              onReset={reset}
              customized={customized}
            />
          </div>
        </form>
      </Card>

      {statusMessage && (
        <Alert
          role="status"
          aria-live="polite"
          className="items-center border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
        >
          <CheckCircle2 aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{statusMessage}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setStatusMessage(null)}
            >
              Dismiss
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {loadError && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{loadError}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => void fetchUsers(submittedFilters, lastRequestedOffsetRef.current)}
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Retry</span>
            </Button>
          </AlertDescription>
        </Alert>
      )}

      <Card className="flex flex-col gap-0 overflow-hidden py-0">
        <DataTable
          columns={visibleColumns}
          rows={users}
          caption="User accounts"
          getRowKey={(entry) => entry.id}
          loading={showUsersLoading}
          loadingLabel="Loading users"
          emptyMessage="No users match the current filters."
          sort={submittedFilters.sort}
          onSortChange={handleSortChange}
          filters={tableFilters}
          onFilterChange={handleTableFilterChange}
          containerClassName="max-h-[min(65dvh,42rem)]"
        />

        {(users.length > 0 || total > 0) && (
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border px-3.5 py-2.5 font-mono text-xs text-muted-foreground tabular-nums">
            <span>
              Showing {startNum}–{endNum} of {total}
            </span>
            <div className="inline-flex items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                size="compact"
                disabled={!hasPrev || loading}
                onClick={() =>
                  void fetchUsers(submittedFilters, Math.max(0, offset - PAGE_SIZE))
                }
              >
                <ChevronLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Previous</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="compact"
                disabled={!hasNext || loading}
                onClick={() => void fetchUsers(submittedFilters, offset + PAGE_SIZE)}
              >
                <span>Next</span>
                <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              </Button>
            </div>
          </div>
        )}
      </Card>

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
        tenantRequireMfa={tenantRequireMfa}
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

      <ResetTotpDialog
        open={resettingTotpUser !== null}
        user={resettingTotpUser}
        currentUserId={currentUserId}
        onClose={() => setResettingTotpUser(null)}
        onResetComplete={(updated, sessionRevokedForSelf) => {
          if (sessionRevokedForSelf) {
            onSelfSessionRevoked?.();
            return;
          }
          setStatusMessage(
            `Reset 2FA for ${updated.display_name} (${updated.email}). Active sessions have been revoked.`,
          );
          void fetchUsers(submittedFilters, offset);
        }}
      />
    </section>
  );
}
