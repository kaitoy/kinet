import {
  AlertCircle,
  ArrowLeft,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  KeyRound,
  Pencil,
  Power,
  RotateCcw,
  Search,
  UserPlus,
} from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import {
  Table,
  TableBody,
  TableCaption,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import { cn, fromSelectValue, toSelectValue } from '@/lib/utils';
import { RoleBadge, UserStatusBadge, useDelayedPending } from '@/shared/DesignPrimitives';
import { apiFetch } from '@/shared/api';
import {
  USER_ROLES,
  USER_ROLE_LABELS,
  type ManagedUserRecord,
  type UserListResponse,
  type UserRole,
} from '@/shared/types';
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
  const showUsersLoading = useDelayedPending(loading && users.length === 0);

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
      const role = fromSelectValue(filters.role);
      const isActive = fromSelectValue(filters.isActive);

      if (trimmedQuery) {
        params.set('q', trimmedQuery);
      }
      if (role) {
        params.set('role', role);
      }
      if (isActive !== '') {
        params.set('is_active', isActive);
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
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="User Management">
      <Card className="gap-3 p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="inline-flex flex-wrap items-baseline gap-2.5">
            <h2 className="text-xl leading-[1.3] font-bold tracking-[-0.01em] text-foreground">
              User Management
            </h2>
            <span className="font-mono text-xs font-medium text-muted-foreground tabular-nums">
              {total} {total === 1 ? 'user' : 'users'}
            </span>
          </div>

          <div className="inline-flex flex-wrap items-center gap-2">
            {onBackToActive && (
              <Button type="button" variant="outline" size="compact" onClick={onBackToActive}>
                <ArrowLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Back to Tickets</span>
              </Button>
            )}
            <Button type="button" size="compact" onClick={() => setCreateOpen(true)}>
              <UserPlus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>New User</span>
            </Button>
          </div>
        </div>

        <form
          role="search"
          aria-label="Filter users"
          className="grid grid-cols-1 items-end gap-2.5 sm:grid-cols-2 lg:grid-cols-[minmax(14rem,1.5fr)_minmax(10rem,1fr)_minmax(10rem,1fr)_auto]"
          onSubmit={handleSearchSubmit}
        >
          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-q`}
              className="text-[0.78125rem] leading-[1.28] font-semibold text-muted-foreground"
            >
              Search
            </Label>
            <div className="relative min-w-0">
              <Search
                className="pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"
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
                value={draftFilters.q}
                onChange={(event) =>
                  setDraftFilters((prev) => ({ ...prev, q: event.target.value }))
                }
                className="ps-8"
              />
            </div>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-role`}
              className="text-[0.78125rem] leading-[1.28] font-semibold text-muted-foreground"
            >
              Role
            </Label>
            <Select
              value={toSelectValue(draftFilters.role)}
              onValueChange={(nextValue) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  role: fromSelectValue(nextValue) as UserRole | '',
                }))
              }
            >
              <SelectTrigger id={`${idPrefix}-role`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={toSelectValue('')}>All roles</SelectItem>
                {USER_ROLES.map((role) => (
                  <SelectItem key={role} value={role}>
                    {USER_ROLE_LABELS[role]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex min-w-0 flex-col gap-1">
            <Label
              htmlFor={`${idPrefix}-status`}
              className="text-[0.78125rem] leading-[1.28] font-semibold text-muted-foreground"
            >
              Status
            </Label>
            <Select
              value={toSelectValue(draftFilters.isActive)}
              onValueChange={(nextValue) =>
                setDraftFilters((prev) => ({
                  ...prev,
                  isActive: fromSelectValue(nextValue) as '' | 'true' | 'false',
                }))
              }
            >
              <SelectTrigger id={`${idPrefix}-status`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={toSelectValue('')}>All statuses</SelectItem>
                <SelectItem value="true">Active</SelectItem>
                <SelectItem value="false">Inactive</SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div className="flex flex-wrap items-center gap-2">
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
        {showUsersLoading ? (
          <div
            role="status"
            aria-busy="true"
            aria-label="Loading users"
            className="space-y-2.5 p-4"
          >
            <span className="sr-only">Loading user accounts...</span>
            {[0, 1, 2, 3, 4].map((index) => (
              <div
                key={index}
                aria-hidden="true"
                className="grid grid-cols-[1.2fr_1.5fr_auto_auto_1fr_auto] items-center gap-3 rounded-[var(--radius-control)] border border-border px-3 py-2.5"
              >
                <Skeleton className="h-4 w-32" />
                <Skeleton className="h-4 w-44" />
                <Skeleton className="h-5 w-20 rounded-full" />
                <Skeleton className="h-5 w-16 rounded-full" />
                <Skeleton className="h-4 w-28" />
                <Skeleton className="h-7 w-40" />
              </div>
            ))}
          </div>
        ) : !loading && users.length === 0 ? (
          <div className="grid place-content-center justify-items-center gap-2 p-8 text-center text-muted-foreground">
            <p className="text-sm">No users match the current filters.</p>
          </div>
        ) : users.length > 0 ? (
          <div
            tabIndex={0}
            role="region"
            aria-labelledby={tableCaptionId}
            className="max-h-[min(65dvh,42rem)] max-w-full overflow-auto overscroll-contain focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-inset focus-visible:ring-ring [&>[data-slot=table-container]]:overflow-visible"
          >
            <Table className="border-separate border-spacing-0 text-[0.8125rem] leading-[1.3846]">
              <TableCaption id={tableCaptionId} className="sr-only">
                User accounts
              </TableCaption>
              <TableHeader className="sticky top-0 z-10 bg-muted">
                <TableRow className="hover:bg-transparent">
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Display Name
                  </TableHead>
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Email
                  </TableHead>
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Role
                  </TableHead>
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Status
                  </TableHead>
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Created
                  </TableHead>
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Updated
                  </TableHead>
                  <TableHead className="h-9 border-b border-border bg-muted px-3.5 text-[0.78125rem]">
                    Actions
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody className="[&_tr:not(:last-child)>td]:border-b [&_tr:not(:last-child)>th]:border-b [&_tr>*]:border-border">
                {users.map((entry) => {
                  const isSelf = entry.id === currentUserId;
                  return (
                    <TableRow key={entry.id}>
                      <TableHead
                        scope="row"
                        className="px-3.5 py-2.5 font-semibold whitespace-normal text-foreground"
                      >
                        <span className="inline-flex flex-wrap items-center gap-1.5">
                          <span>{entry.display_name}</span>
                          {isSelf && (
                            <Badge
                              variant="outline"
                              className="border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] font-mono text-[0.71875rem] text-[var(--color-on-accent-soft)]"
                            >
                              (You)
                            </Badge>
                          )}
                        </span>
                      </TableHead>
                      <TableCell className="px-3.5 py-2.5 font-mono text-[0.8125rem] break-words whitespace-normal">
                        {entry.email}
                      </TableCell>
                      <TableCell className="px-3.5 py-2.5">
                        <RoleBadge role={entry.role} variant="table" />
                      </TableCell>
                      <TableCell className="px-3.5 py-2.5">
                        <UserStatusBadge isActive={entry.is_active} />
                      </TableCell>
                      <TableCell className="px-3.5 py-2.5">
                        <time
                          dateTime={entry.created_at}
                          title={formatTimestamp(entry.created_at)}
                          className="font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums"
                        >
                          {formatTimestamp(entry.created_at)}
                        </time>
                      </TableCell>
                      <TableCell className="px-3.5 py-2.5">
                        <time
                          dateTime={entry.updated_at}
                          title={formatTimestamp(entry.updated_at)}
                          className="font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums"
                        >
                          {formatTimestamp(entry.updated_at)}
                        </time>
                      </TableCell>
                      <TableCell className="px-3.5 py-2.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <Button
                            type="button"
                            variant="outline"
                            size="compact"
                            aria-label={`Edit ${entry.display_name}`}
                            onClick={() => setEditingUser(entry)}
                          >
                            <Pencil
                              className="size-3.5 shrink-0"
                              aria-hidden="true"
                              focusable="false"
                            />
                            <span>Edit</span>
                          </Button>
                          <Button
                            type="button"
                            variant="outline"
                            size="compact"
                            aria-label={`Reset Password for ${entry.display_name}`}
                            onClick={() => setResettingUser(entry)}
                          >
                            <KeyRound
                              className="size-3.5 shrink-0"
                              aria-hidden="true"
                              focusable="false"
                            />
                            <span>Reset Password</span>
                          </Button>
                          <Button
                            type="button"
                            variant="outline"
                            size="compact"
                            className={cn(
                              entry.is_active &&
                                'border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)]',
                            )}
                            aria-label={`${
                              entry.is_active ? 'Deactivate' : 'Activate'
                            } ${entry.display_name}`}
                            onClick={() => setTogglingUser(entry)}
                          >
                            <Power
                              className="size-3.5 shrink-0"
                              aria-hidden="true"
                              focusable="false"
                            />
                            <span>{entry.is_active ? 'Deactivate' : 'Activate'}</span>
                          </Button>
                        </div>
                      </TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          </div>
        ) : null}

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
