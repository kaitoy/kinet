import { AlertCircle, Plus, ShieldCheck } from 'lucide-react';
import { useId, useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { UserStatusBadge, WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { MIN_PASSWORD_CHARS } from '@/shared/PasswordFields';
import type { PlatformTenant } from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { ACTIVE_FILTER, type PlatformColumn, PlatformTable } from './PlatformTable';
import { usePlatformList } from '@/shared/usePlatformList';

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
  { key: 'admin_password', label: 'Initial password', type: 'password', hint: `At least ${MIN_PASSWORD_CHARS} characters.` },
];

const COLUMNS: readonly PlatformColumn<PlatformTenant>[] = [
  {
    id: 'display_name',
    header: 'Display name',
    sortField: 'display_name',
    filterField: 'display_name',
    filter: { kind: 'text', placeholder: 'Filter display name...' },
    cell: (tenant) => (
      <Link
        to={`/platform/tenants/${tenant.id}`}
        className="font-semibold text-foreground underline-offset-2 hover:underline"
      >
        {tenant.display_name}
      </Link>
    ),
  },
  {
    id: 'slug',
    header: 'Tenant name',
    sortField: 'slug',
    filterField: 'slug',
    filter: { kind: 'text', placeholder: 'Filter tenant name...' },
    className: 'font-mono text-xs',
    cell: (tenant) => tenant.slug,
  },
  {
    id: 'user_count',
    header: 'Users',
    sortField: 'user_count',
    className: 'tabular-nums',
    cell: (tenant) => tenant.user_count,
  },
  {
    id: 'is_active',
    header: 'Status',
    sortField: 'is_active',
    filterField: 'is_active',
    filter: ACTIVE_FILTER,
    noTruncate: true,
    cell: (tenant) => <UserStatusBadge isActive={tenant.is_active} />,
  },
  {
    id: 'require_mfa',
    header: 'MFA',
    sortField: 'require_mfa',
    filterField: 'require_mfa',
    filter: {
      kind: 'select',
      allLabel: 'All MFA policies',
      options: [
        { value: 'true', label: 'Required' },
        { value: 'false', label: 'Optional' },
      ],
    },
    noTruncate: true,
    cell: (tenant) =>
      tenant.require_mfa ? (
        <Badge
          variant="outline"
          className="gap-1 border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] font-mono text-[0.71875rem] leading-[1.3913] text-[var(--color-resolved-fg)] forced-colors:border-[CanvasText]"
        >
          <ShieldCheck className="size-3 shrink-0" aria-hidden="true" focusable="false" />
          <span>Required</span>
        </Badge>
      ) : (
        <span className="text-xs text-muted-foreground">Optional</span>
      ),
  },
  {
    id: 'created_at',
    header: 'Created',
    sortField: 'created_at',
    noTruncate: true,
    className: 'font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums',
    cell: (tenant) => formatTimestamp(tenant.created_at),
  },
];

/** Lists every tenant and creates new ones together with their first admin. */
export function TenantsView() {
  const list = usePlatformList<PlatformTenant>('/api/v1/platform/tenants');
  const total = list.data?.total;
  const { run, pending, error } = useAdminRequest();
  const [createOpen, setCreateOpen] = useState(false);
  const [draft, setDraft] = useState(EMPTY_DRAFT);
  const idPrefix = useId();

  async function handleCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (await run('/api/v1/platform/tenants', 'POST', draft)) {
      setDraft(EMPTY_DRAFT);
      setCreateOpen(false);
      list.reload();
    }
  }

  const message = error ?? list.error;
  return (
    <section aria-label="Tenants" className="flex flex-col gap-3.5">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="Tenants"
          count={total === undefined ? undefined : `${total} ${total === 1 ? 'tenant' : 'tenants'}`}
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

      <Card className="flex min-w-0 flex-col gap-0 overflow-hidden py-0">
        <PlatformTable
          list={list}
          columns={COLUMNS}
          caption="Tenants"
          emptyMessage="There are no tenants yet."
        />
      </Card>
    </section>
  );
}
