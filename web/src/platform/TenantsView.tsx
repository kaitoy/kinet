import { AlertCircle, Plus } from 'lucide-react';
import { useId, useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { Alert, AlertDescription } from '@/components/ui/alert';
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
import { UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import type { PlatformTenant } from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { usePlatformList } from './usePlatformList';

const EMPTY_DRAFT = {
  display_name: '',
  slug: '',
  admin_display_name: '',
  admin_email: '',
  admin_password: '',
};

const FIELDS: readonly {
  key: keyof typeof EMPTY_DRAFT;
  label: string;
  type?: string;
  hint?: string;
}[] = [
  { key: 'display_name', label: 'Display name' },
  {
    key: 'slug',
    label: 'Tenant name',
    hint: 'Typed at sign-in. Lowercase letters, digits, and hyphens. It cannot be changed later.',
  },
  { key: 'admin_display_name', label: 'First admin’s name' },
  { key: 'admin_email', label: 'First admin’s email', type: 'email' },
  { key: 'admin_password', label: 'Initial password', type: 'password', hint: 'At least 8 characters.' },
];

/** Lists every tenant and creates new ones together with their first admin. */
export function TenantsView() {
  const { items: tenants, error: listError, reload } = usePlatformList<PlatformTenant>(
    '/api/v1/platform/tenants',
  );
  const { run, pending, error } = useAdminRequest();
  const [createOpen, setCreateOpen] = useState(false);
  const [draft, setDraft] = useState(EMPTY_DRAFT);
  const idPrefix = useId();

  async function handleCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (await run('/api/v1/platform/tenants', 'POST', draft)) {
      setDraft(EMPTY_DRAFT);
      setCreateOpen(false);
      reload();
    }
  }

  const message = error ?? listError;
  return (
    <section aria-label="Tenants" className="flex flex-col gap-3.5">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="Tenants"
          count={tenants ? `${tenants.length} ${tenants.length === 1 ? 'tenant' : 'tenants'}` : undefined}
          actions={
            <Button type="button" size="compact" onClick={() => setCreateOpen((prev) => !prev)}>
              {!createOpen && (
                <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              )}
              <span>{createOpen ? 'Cancel' : 'New Tenant'}</span>
            </Button>
          }
        />
        {createOpen && (
          <form
            aria-label="New tenant"
            autoComplete="off"
            className="grid grid-cols-1 items-start gap-3 sm:grid-cols-2"
            onSubmit={(event) => void handleCreate(event)}
          >
            {FIELDS.map((field) => (
              <div key={field.key} className="flex flex-col gap-1">
                <Label htmlFor={`${idPrefix}-${field.key}`}>{field.label}</Label>
                <Input
                  id={`${idPrefix}-${field.key}`}
                  type={field.type ?? 'text'}
                  autoComplete={field.type === 'password' ? 'new-password' : 'off'}
                  required
                  aria-describedby={field.hint ? `${idPrefix}-${field.key}-hint` : undefined}
                  value={draft[field.key]}
                  onChange={(event) => {
                    const { value } = event.target;
                    setDraft((prev) => ({ ...prev, [field.key]: value }));
                  }}
                />
                {field.hint && (
                  <p
                    id={`${idPrefix}-${field.key}-hint`}
                    className="text-xs text-muted-foreground"
                  >
                    {field.hint}
                  </p>
                )}
              </div>
            ))}
            <div className="sm:col-span-2">
              <Button type="submit" size="compact" disabled={pending}>
                Create Tenant
              </Button>
            </div>
          </form>
        )}
      </Card>

      {message && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{message}</AlertDescription>
        </Alert>
      )}

      <Card className="gap-0 overflow-x-auto p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Display name</TableHead>
              <TableHead>Tenant name</TableHead>
              <TableHead>Users</TableHead>
              <TableHead>Status</TableHead>
              <TableHead>Created</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {tenants?.map((tenant) => (
              <TableRow key={tenant.id}>
                <TableCell>
                  <Link
                    to={`/platform/tenants/${tenant.id}`}
                    className="font-semibold text-foreground underline-offset-2 hover:underline"
                  >
                    {tenant.display_name}
                  </Link>
                </TableCell>
                <TableCell className="font-mono text-xs">{tenant.slug}</TableCell>
                <TableCell className="tabular-nums">{tenant.user_count}</TableCell>
                <TableCell>
                  <UserStatusBadge isActive={tenant.is_active} />
                </TableCell>
                <TableCell>{new Date(tenant.created_at).toLocaleDateString()}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>
    </section>
  );
}
