import { AlertCircle, Power, ShieldCheck, UserCog } from 'lucide-react';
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
import { Separator } from '@/components/ui/separator';
import { Switch } from '@/components/ui/switch';
import { RoleBadge, UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import {
  USER_ROLES,
  USER_ROLE_LABELS,
  isWorkbenchRole,
  type PlatformTenant,
  type PlatformTenantUser,
} from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { useAsyncAction } from '@/shared/useAsyncAction';
import { useApiResource } from '@/shared/useApiResource';
import { ACTIVE_FILTER, type PlatformColumn, PlatformTable } from '@/shared/PlatformTable';
import { usePlatformList } from '@/shared/usePlatformList';

/** One tenant: rename or disable it, and find the user to impersonate. */
export function TenantDetailView() {
  const { tenantId = '' } = useParams<{ tenantId: string }>();
  const { impersonate } = useAuth();
  const navigate = useNavigate();
  const idPrefix = useId();
  const tenantPath = `/api/v1/platform/tenants/${encodeURIComponent(tenantId)}`;

  const [search, setSearch] = useState('');

  const tenantResource = useApiResource<PlatformTenant>(tenantPath);
  const users = usePlatformList<PlatformTenantUser>(`${tenantPath}/users`, search);
  const { run, pending, error } = useAdminRequest();
  const [confirmDisable, setConfirmDisable] = useState(false);
  const impersonation = useAsyncAction();

  const tenant = tenantResource.data;
  const [name, setName] = useState('');
  useEffect(() => setName(tenant?.display_name ?? ''), [tenant?.display_name]);

  async function save(
    changes: Partial<Pick<PlatformTenant, 'display_name' | 'is_active' | 'require_mfa'>>,
  ) {
    if (await run(tenantPath, 'PATCH', changes)) {
      tenantResource.reload();
    }
  }

  async function handleImpersonate(target: PlatformTenantUser) {
    if (
      await impersonation.run(
        () => impersonate(target.id),
        'The impersonation could not be started.',
      )
    ) {
      navigate(isWorkbenchRole(target.role) ? '/ops' : '/portal');
    }
  }

  const columns: PlatformColumn<PlatformTenantUser>[] = [
    {
      id: 'display_name',
      header: 'Name',
      sortField: 'display_name',
      filterField: 'display_name',
      filter: { kind: 'text', placeholder: 'Filter name...' },
      className: 'font-medium',
      cell: (entry) => entry.display_name,
    },
    {
      id: 'email',
      header: 'Email',
      sortField: 'email',
      filterField: 'email',
      filter: { kind: 'text', placeholder: 'Filter email...' },
      className: 'font-mono text-xs',
      cell: (entry) => entry.email,
    },
    {
      id: 'role',
      header: 'Role',
      sortField: 'role',
      filterField: 'role',
      filter: {
        kind: 'select',
        allLabel: 'All roles',
        options: USER_ROLES.map((role) => ({ value: role, label: USER_ROLE_LABELS[role] })),
      },
      noTruncate: true,
      cell: (entry) => <RoleBadge role={entry.role} />,
    },
    {
      id: 'is_active',
      header: 'Status',
      sortField: 'is_active',
      filterField: 'is_active',
      filter: ACTIVE_FILTER,
      noTruncate: true,
      cell: (entry) => <UserStatusBadge isActive={entry.is_active} />,
    },
    {
      id: 'action',
      header: 'Action',
      noTruncate: true,
      cell: (entry) => (
        <Button
          type="button"
          variant="outline"
          size="compact"
          aria-label={`Impersonate ${entry.display_name}`}
          disabled={!entry.is_active || !tenant?.is_active || impersonation.pending}
          onClick={() => void handleImpersonate(entry)}
        >
          <UserCog className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
          <span>Impersonate</span>
        </Button>
      ),
    },
  ];

  const message = impersonation.error ?? error ?? tenantResource.error ?? users.error;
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
          <>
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
            <Separator />
            <div className="flex flex-col gap-1.5">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex items-center gap-2">
                  <ShieldCheck
                    className="size-4 shrink-0 text-muted-foreground"
                    aria-hidden="true"
                    focusable="false"
                  />
                  <Label
                    htmlFor={`${idPrefix}-require-mfa`}
                    className="text-sm font-semibold text-foreground"
                  >
                    Require multi-factor authentication
                  </Label>
                </div>
                <Switch
                  id={`${idPrefix}-require-mfa`}
                  checked={tenant.require_mfa}
                  disabled={pending}
                  aria-describedby={`${idPrefix}-require-mfa-desc`}
                  onCheckedChange={(checked) => void save({ require_mfa: checked })}
                />
              </div>
              <p
                id={`${idPrefix}-require-mfa-desc`}
                className="text-xs leading-relaxed text-muted-foreground"
              >
                When enabled, members without an authenticator app must enroll at their next
                password sign-in and cannot disable MFA on their Profile. Existing active sessions
                remain signed in.
              </p>
            </div>
          </>
        )}
      </Card>

      {message && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{message}</AlertDescription>
        </Alert>
      )}

      <Card className="flex min-w-0 flex-col gap-0 overflow-hidden py-0">
        <div className="flex max-w-80 flex-col gap-1 p-4">
          <Label htmlFor={`${idPrefix}-search`}>Find a user</Label>
          <Input
            id={`${idPrefix}-search`}
            type="search"
            placeholder="Name or email"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <PlatformTable
          list={users}
          columns={columns}
          caption="Users"
          emptyMessage="No users match."
        />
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
