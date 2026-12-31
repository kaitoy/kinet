import { useEffect, useState } from 'react';
import { useLocation } from 'react-router-dom';
import { Button } from '@/components/ui/button';
import { RetryAlert } from '@/components/ui/retry-alert';
import { Skeleton } from '@/components/ui/skeleton';
import { apiFetch } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import { type AuthorizationPreview, USER_ROLE_LABELS } from '@/shared/types';
import { useAsyncAction } from '@/shared/useAsyncAction';
import { useApiResource } from '@/shared/useApiResource';
import { AuthCard, AuthLink } from './AuthCard';
import { useAuth } from './AuthContext';

const AUTHORIZATION_PATH = '/api/v1/oauth/authorization';

/** Props for {@link OAuthAuthorizePage}. */
export interface OAuthAuthorizePageProps {
  /** Leaves for the address that hands the decision to the app. Replaced in tests. */
  leave?: (url: string) => void;
}

/**
 * Consent page of the OAuth flow (`/oauth/authorize?...`), which an MCP client such as Claude opens
 * to act as the signed-in user. The server checks the request and names the app.
 */
export default function OAuthAuthorizePage({
  leave = (url) => window.location.assign(url),
}: OAuthAuthorizePageProps) {
  useWorkspaceTheme('portal');
  const { user, impersonatedBy } = useAuth();

  useEffect(() => {
    document.title = 'Connect an app | kinet';
  }, []);

  if (!user) {
    return null;
  }
  if (user.role === 'super_admin' || impersonatedBy) {
    return (
      <AuthCard
        title="This account cannot connect apps"
        description={
          impersonatedBy
            ? 'Apps cannot be connected while you act as another user.'
            : 'Platform administrators cannot connect apps. Sign in with an account of a tenant.'
        }
      >
        <p className="text-center text-sm">
          <AuthLink to="/">Return to kinet</AuthLink>
        </p>
      </AuthCard>
    );
  }
  return <Consent leave={leave} />;
}

function Consent({ leave }: { leave: (url: string) => void }) {
  const { user, tenant } = useAuth();
  const { search } = useLocation();
  const { data: app, error, reload } = useApiResource<AuthorizationPreview>(
    `${AUTHORIZATION_PATH}${search}`,
  );
  const { run, pending, error: decideError } = useAsyncAction();
  // Stays set while the browser is leaving, so that nothing can be decided twice.
  const [left, setLeft] = useState(false);

  async function decide(approve: boolean) {
    await run(async () => {
      const { redirect_to } = await apiFetch<{ redirect_to: string }>(AUTHORIZATION_PATH, {
        method: 'POST',
        body: JSON.stringify({ request: Object.fromEntries(new URLSearchParams(search)), approve }),
      });
      setLeft(true);
      leave(redirect_to);
    }, 'Unable to answer the app. Please try again.');
  }

  if (error || !app || !user) {
    return (
      <AuthCard title="Connect an app" description="An app wants to work with kinet as you.">
        {error ? (
          <RetryAlert message={error} onRetry={reload} />
        ) : (
          <Skeleton className="h-24 w-full" />
        )}
        <p className="text-center text-sm">
          <AuthLink to="/">Return to kinet</AuthLink>
        </p>
      </AuthCard>
    );
  }

  return (
    <AuthCard
      title={`Connect ${app.client_name}?`}
      description={`${app.client_name} (${app.client_host}) wants to work with tickets as you.`}
      error={decideError}
    >
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
        <dt className="text-muted-foreground">Account</dt>
        <dd className="min-w-0 break-words text-foreground">
          {user.display_name} ({user.email})
        </dd>
        <dt className="text-muted-foreground">Tenant</dt>
        <dd className="min-w-0 break-words text-foreground">{tenant?.display_name ?? '—'}</dd>
        <dt className="text-muted-foreground">Role</dt>
        <dd className="text-foreground">{USER_ROLE_LABELS[user.role]}</dd>
        <dt className="text-muted-foreground">Returns to</dt>
        <dd className="min-w-0 break-words text-foreground">
          {app.redirect_is_local ? `${app.redirect_host} (this computer)` : app.redirect_host}
        </dd>
      </dl>
      <p className="text-sm text-muted-foreground">
        It can read, create and change every ticket that you can, under your name, until you
        disconnect it on your Profile page. If you are given a higher role later, the app gets the
        permissions of that role too, without asking you again.
      </p>
      {app.redirect_is_local && (
        <p className="text-sm font-medium text-foreground">
          Continue only if you just started this from {app.client_name} on this computer.
        </p>
      )}
      <div className="flex flex-col gap-2">
        <Button
          type="button"
          className="w-full"
          disabled={pending || left}
          onClick={() => void decide(true)}
        >
          Allow
        </Button>
        <Button
          type="button"
          variant="outline"
          className="w-full"
          disabled={pending || left}
          onClick={() => void decide(false)}
        >
          Deny
        </Button>
      </div>
    </AuthCard>
  );
}
