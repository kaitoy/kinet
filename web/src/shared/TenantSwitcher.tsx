import { useNavigate } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { SELECT_EMPTY_VALUE } from '@/lib/utils';
import type { Page, PlatformTenant } from './types';
import { useAsyncAction } from './useAsyncAction';
import { usePlatformResource } from './usePlatformResource';

/**
 * App-bar control with which a super admin opens one tenant's Operator Workbench read-only,
 * switches to another, or returns to Platform Administration. Renders nothing for other users.
 */
export function TenantSwitcher() {
  const { user } = useAuth();
  return user?.role === 'super_admin' ? <TenantSelect /> : null;
}

function TenantSelect() {
  const { tenant, selectTenant } = useAuth();
  const navigate = useNavigate();
  // ponytail: first 1000 tenants; add a search box beyond that.
  const { data, error: listError, reload } = usePlatformResource<Page<PlatformTenant>>(
    '/api/v1/platform/tenants?limit=1000&offset=0',
  );
  const { run, pending, error: selectError } = useAsyncAction();
  const error = selectError ?? listError;
  const tenants = data?.items ?? [];

  async function handleChange(value: string) {
    const tenantId = value === SELECT_EMPTY_VALUE ? null : value;
    if (await run(() => selectTenant(tenantId), 'The tenant could not be opened.')) {
      navigate(tenantId ? '/ops' : '/platform');
    }
  }

  // Until the list has loaded, the current tenant is the only known choice.
  const choices =
    tenant && !tenants.some((item) => item.id === tenant.id) ? [tenant, ...tenants] : tenants;

  return (
    <div className="flex min-w-0 items-center gap-2">
      {error && (
        <span role="alert" className="text-xs font-medium text-[var(--color-critical-fg)]">
          {error}
        </span>
      )}
      <Select
        value={tenant?.id ?? SELECT_EMPTY_VALUE}
        disabled={pending}
        onValueChange={(value) => void handleChange(value)}
        onOpenChange={(open) => {
          if (open) {
            reload();
          }
        }}
      >
        <SelectTrigger aria-label="Browse tenant" className="h-8 w-44 text-xs">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={SELECT_EMPTY_VALUE}>No tenant</SelectItem>
          {choices.map((item) => (
            <SelectItem key={item.id} value={item.id}>
              {item.display_name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}
