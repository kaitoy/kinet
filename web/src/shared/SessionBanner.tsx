import { Eye, UserCog } from 'lucide-react';
import { useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { useAuth } from '@/auth/AuthContext';
import { Button } from '@/components/ui/button';
import { getErrorMessage } from './api';

const BANNER_CLASSES =
  'flex shrink-0 flex-wrap items-center justify-center gap-x-3 gap-y-1 border-b px-4 py-1.5 text-xs font-medium';

/**
 * Strip above the app bar that keeps a super admin aware of whose data is on screen: whom they
 * are impersonating, with the way out, or which tenant they are browsing read-only.
 */
export function SessionBanner() {
  const { user, tenant, impersonatedBy, stopImpersonating } = useAuth();
  const navigate = useNavigate();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (user && impersonatedBy) {
    const handleStop = async () => {
      setPending(true);
      setError(null);
      try {
        await stopImpersonating();
        navigate('/platform');
      } catch (err) {
        setError(getErrorMessage(err, 'The impersonation could not be stopped.'));
        setPending(false);
      }
    };
    return (
      <div
        role="status"
        className={`${BANNER_CLASSES} border-[var(--color-high-border)] bg-[var(--color-high-bg)] text-[var(--color-high-fg)]`}
      >
        <UserCog className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span>
          {error ??
            `Acting as ${user.display_name} (${user.email}) in ${tenant?.display_name ?? 'their tenant'}. Your changes are saved under their name.`}
        </span>
        <Button
          type="button"
          variant="outline"
          size="compact"
          disabled={pending}
          onClick={() => void handleStop()}
        >
          Stop impersonating
        </Button>
      </div>
    );
  }

  if (user?.role === 'super_admin' && tenant) {
    return (
      <div
        role="status"
        className={`${BANNER_CLASSES} border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)]`}
      >
        <Eye className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span>
          Browsing {tenant.display_name} read-only. To make changes, impersonate one of its users.
        </span>
      </div>
    );
  }

  return null;
}
