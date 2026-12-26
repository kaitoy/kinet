import { AlertCircle, Power, UserCog } from 'lucide-react';
import { useEffect, useId, useState, type FormEvent } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import { Alert, AlertDescription } from '@/components/ui/alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import { RoleBadge, UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import { getErrorMessage } from '@/shared/api';
import { isWorkbenchRole, type PlatformTenant, type PlatformTenantUser } from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { usePlatformList } from './usePlatformList';

const SEARCH_DEBOUNCE_MS = 250;

/** One tenant: rename or disable it, and find the user to impersonate. */
export function TenantDetailView() {
  const { tenantId = '' } = useParams<{ tenantId: string }>();
  const { impersonate } = useAuth();
  const navigate = useNavigate();
  const idPrefix = useId();
  const tenantPath = `/api/v1/platform/tenants/${encodeURIComponent(tenantId)}`;

  const [search, setSearch] = useState('');
  const [query, setQuery] = useState('');
  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(search.trim()), SEARCH_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [search]);

  const tenants = usePlatformList<PlatformTenant>('/api/v1/platform/tenants');
  const users = usePlatformList<PlatformTenantUser>(
    `${tenantPath}/users?q=${encodeURIComponent(query)}`,
  );
  const { run, pending, error } = useAdminRequest();
  const [confirmDisable, setConfirmDisable] = useState(false);
  const [startingUserId, setStartingUserId] = useState<string | null>(null);
  const [startError, setStartError] = useState<string | null>(null);

  const tenant = tenants.items?.find((item) => item.id === tenantId);
  const [name, setName] = useState('');
  useEffect(() => setName(tenant?.display_name ?? ''), [tenant?.display_name]);

  async function save(changes: Partial<Pick<PlatformTenant, 'display_name' | 'is_active'>>) {
    if (await run(tenantPath, 'PATCH', changes)) {
      tenants.reload();
    }
  }

  async function handleImpersonate(target: PlatformTenantUser) {
    setStartingUserId(target.id);
    setStartError(null);
    try {
      await impersonate(target.id);
      navigate(isWorkbenchRole(target.role) ? '/ops' : '/portal');
    } catch (err) {
      setStartError(getErrorMessage(err, 'The impersonation could not be started.'));
      setStartingUserId(null);
    }
  }

  const message = startError ?? error ?? tenants.error ?? users.error;
  return (
    <section aria-label="Tenant" className="flex flex-col gap-3.5">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title={tenant?.display_name ?? 'Tenant'}
          count={tenant?.slug}
          onBack={() => navigate('/platform/tenants')}
          backLabel="Back to Tenants"
          actions={
            tenant && (
              <Button
                type="button"
                variant="outline"
                size="compact"
                disabled={pending}
                onClick={() =>
                  tenant.is_active ? setConfirmDisable(true) : void save({ is_active: true })
                }
              >
                <Power className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>{tenant.is_active ? 'Disable Tenant' : 'Enable Tenant'}</span>
              </Button>
            )
          }
        />
        {tenant && (
          <form
            aria-label="Tenant settings"
            className="flex flex-wrap items-end gap-2"
            onSubmit={(event: FormEvent<HTMLFormElement>) => {
              event.preventDefault();
              void save({ display_name: name });
            }}
          >
            <div className="flex min-w-64 flex-col gap-1">
              <Label htmlFor={`${idPrefix}-name`}>Display name</Label>
              <Input
                id={`${idPrefix}-name`}
                required
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </div>
            <Button
              type="submit"
              size="compact"
              disabled={pending || !name.trim() || name.trim() === tenant.display_name}
            >
              Save
            </Button>
            <UserStatusBadge isActive={tenant.is_active} />
          </form>
        )}
      </Card>

      {message && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{message}</AlertDescription>
        </Alert>
      )}

      <Card className="gap-3 overflow-x-auto p-4">
        <div className="flex max-w-80 flex-col gap-1">
          <Label htmlFor={`${idPrefix}-search`}>Find a user</Label>
          <Input
            id={`${idPrefix}-search`}
            type="search"
            placeholder="Name or email"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Email</TableHead>
              <TableHead>Role</TableHead>
              <TableHead>Status</TableHead>
              <TableHead>Action</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {users.items?.map((entry) => (
              <TableRow key={entry.id}>
                <TableCell className="font-medium">{entry.display_name}</TableCell>
                <TableCell className="font-mono text-xs">{entry.email}</TableCell>
                <TableCell>
                  <RoleBadge role={entry.role} />
                </TableCell>
                <TableCell>
                  <UserStatusBadge isActive={entry.is_active} />
                </TableCell>
                <TableCell>
                  <Button
                    type="button"
                    variant="outline"
                    size="compact"
                    aria-label={`Impersonate ${entry.display_name}`}
                    disabled={
                      !entry.is_active || !tenant?.is_active || startingUserId !== null
                    }
                    onClick={() => void handleImpersonate(entry)}
                  >
                    <UserCog className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>Impersonate</span>
                  </Button>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
        {users.items?.length === 0 && (
          <p className="text-sm text-muted-foreground">No users match.</p>
        )}
      </Card>

      <AlertDialog open={confirmDisable} onOpenChange={setConfirmDisable}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Disable {tenant?.display_name}?</AlertDialogTitle>
            <AlertDialogDescription>
              Its users can no longer sign in, and those signed in lose access within 15 minutes.
              No data is deleted, and you can enable the tenant again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => void save({ is_active: false })}>
              Disable Tenant
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
