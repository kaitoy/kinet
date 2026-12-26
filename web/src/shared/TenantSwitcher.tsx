import { useCallback, useEffect, useState } from 'react';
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
import { apiFetch, getErrorMessage } from './api';
import type { PlatformTenant } from './types';

/**
 * App-bar control with which a super admin opens one tenant's Operator Workbench read-only,
 * switches to another, or returns to Platform Administration. Renders nothing for other users.
 */
export function TenantSwitcher() {
  const { user, tenant, selectTenant } = useAuth();
  const navigate = useNavigate();
  const isSuperAdmin = user?.role === 'super_admin';
  const [tenants, setTenants] = useState<PlatformTenant[]>([]);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    apiFetch<PlatformTenant[]>('/api/v1/platform/tenants').then(
      setTenants,
      (err: unknown) => setError(getErrorMessage(err, 'Tenants could not be loaded.')),
    );
  }, []);

  useEffect(() => {
    if (isSuperAdmin) {
      load();
    }
  }, [isSuperAdmin, load]);

  if (!isSuperAdmin) {
    return null;
  }

  async function handleChange(value: string) {
    const tenantId = value === SELECT_EMPTY_VALUE ? null : value;
    setPending(true);
    setError(null);
    try {
      await selectTenant(tenantId);
      navigate(tenantId ? '/ops' : '/platform');
    } catch (err) {
      setError(getErrorMessage(err, 'The tenant could not be opened.'));
    } finally {
      setPending(false);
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
            load();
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
