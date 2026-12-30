import { type FormEvent, useEffect, useState } from 'react';
import { Link, useLocation } from 'react-router-dom';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { MIN_PASSWORD_CHARS } from '@/shared/PasswordFields';
import { useWorkspaceTheme } from '@/shared/theme';
import { AuthCard, AuthLink } from './AuthCard';
import { useAuth } from './AuthContext';
import { signupErrorMessage } from './signupError';

/**
 * Page behind the link in the sign-up email (`/signup/verify#<token>`), where the owner of the
 * address chooses the password. Opening the link alone does nothing, so a mail scanner cannot use
 * it up.
 *
 * Once sign-up completes, the primary link points to the tenant's own subdomain address when
 * available (where the admin signs in because the main host's session does not cross subdomains),
 * falling back to `/ops` on the current host otherwise.
 */
export default function SignupVerifyPage() {
  useWorkspaceTheme('portal');

  const { completeSignup, loading, tenant, tenantUrl, user } = useAuth();
  const token = useLocation().hash.slice(1);
  const [password, setPassword] = useState('');
  const [completed, setCompleted] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffect(() => {
    document.title = 'Complete sign-up | kinet';
  }, []);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }
    setSubmitError(null);
    setIsSubmitting(true);
    try {
      await completeSignup(token, password);
      setCompleted(true);
    } catch (error) {
      setSubmitError(signupErrorMessage(error));
    } finally {
      setIsSubmitting(false);
    }
  }

  if (completed && tenant) {
    return (
      <AuthCard
        title="Your workspace is ready"
        description={
          tenantUrl
            ? "Save your tenant name and address. Sign in at your tenant's address to open your workspace."
            : 'Save this tenant name — you need it each time you sign in.'
        }
      >
        <dl className="space-y-2.5 rounded-[var(--radius-control)] border border-border bg-muted p-3.5">
          <div>
            <dt className="text-xs text-muted-foreground">Tenant name</dt>
            <dd className="font-mono text-sm font-semibold break-all text-foreground">
              {tenant.slug}
            </dd>
          </div>
          {tenantUrl && (
            <div>
              <dt className="text-xs text-muted-foreground">Tenant address</dt>
              <dd className="font-mono text-sm font-semibold break-all text-foreground">
                {tenantUrl}
              </dd>
            </div>
          )}
        </dl>
        <Button asChild className="w-full">
          {tenantUrl ? <a href={tenantUrl}>Sign in</a> : <Link to="/ops">Open workspace</Link>}
        </Button>
      </AuthCard>
    );
  }

  return (
    <AuthCard
      title="Complete sign-up"
      description={
        token
          ? 'Choose a password to create your workspace.'
          : 'This link is incomplete. Open the link from your confirmation email again.'
      }
      error={submitError}
    >
      {token && user && (
        <p className="text-sm text-muted-foreground">
          You are signed in as{' '}
          <strong className="font-semibold break-all text-foreground">{user.email}</strong>.
          Completing sign-up switches this browser to the new account.
        </p>
      )}
      {token && (
        <form
          method="post"
          aria-labelledby="auth-heading"
          onSubmit={handleSubmit}
          className="space-y-4"
        >
          <div className="space-y-1.5">
            <Label htmlFor="signup-password">Password</Label>
            <Input
              id="signup-password"
              name="password"
              type="password"
              required
              className="text-base"
              autoComplete="new-password"
              minLength={MIN_PASSWORD_CHARS}
              aria-describedby="signup-password-hint"
              value={password}
              onChange={(event) => {
                setPassword(event.target.value);
                setSubmitError(null);
              }}
            />
            <p id="signup-password-hint" className="text-xs text-muted-foreground">
              At least {MIN_PASSWORD_CHARS} characters.
            </p>
          </div>
          <Button type="submit" className="w-full" disabled={isSubmitting || loading}>
            {isSubmitting ? 'Creating your workspace...' : 'Complete sign-up'}
          </Button>
        </form>
      )}
      <p className="text-center text-sm">
        <AuthLink to="/signup">Start over</AuthLink>
      </p>
    </AuthCard>
  );
}
