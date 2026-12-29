import { type FormEvent, useEffect, useState } from 'react';
import { Link, useLocation } from 'react-router-dom';
import { Button } from '@/components/ui/button';
import { apiFetch, getErrorMessage } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import type { VerifyEmailResponse } from '@/shared/types';
import { AuthCard, AuthLink } from './AuthCard';
import { useAuth } from './AuthContext';

/**
 * Page behind the link in an email verification message (`/verify-email#<token>`). Links from older
 * messages (`/verify-email?token=<token>`) are accepted too.
 * Opening the link alone does nothing so automated mail scanners cannot consume the token before
 * the recipient clicks the confirmation button.
 */
export default function VerifyEmailPage() {
  useWorkspaceTheme('portal');

  const { user, refreshProfile } = useAuth();
  const location = useLocation();
  const queryToken = new URLSearchParams(location.search).get('token')?.trim() ?? '';
  const hashToken = location.hash.startsWith('#') ? location.hash.slice(1).trim() : '';
  const token = queryToken || hashToken;

  const [verified, setVerified] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffect(() => {
    document.title = 'Verify email | kinet';
  }, []);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!token || isSubmitting) {
      return;
    }
    setSubmitError(null);
    setIsSubmitting(true);
    try {
      await apiFetch<VerifyEmailResponse>('/api/v1/auth/verify-email', {
        method: 'POST',
        body: JSON.stringify({ token }),
      });
      if (user && typeof refreshProfile === 'function') {
        void refreshProfile().catch(() => undefined);
      }
      setVerified(true);
    } catch (error) {
      setSubmitError(
        getErrorMessage(error, 'This verification link is invalid, already used, or expired.'),
      );
    } finally {
      setIsSubmitting(false);
    }
  }

  if (verified) {
    const destination = user ? '/' : '/login';
    const label = user ? 'Return to kinet' : 'Sign in';
    return (
      <AuthCard
        title="Email address verified"
        description="Your email address is confirmed. You will now receive outbound notification emails for your account."
      >
        <Button asChild className="w-full">
          <Link to={destination}>{label}</Link>
        </Button>
      </AuthCard>
    );
  }

  return (
    <AuthCard
      title="Verify your email address"
      description={
        token
          ? 'Confirm this email address to enable outbound notification emails from kinet.'
          : 'This verification link is incomplete. Open the link from your verification email again.'
      }
      error={submitError}
    >
      {token && (
        <form
          method="post"
          aria-labelledby="auth-heading"
          onSubmit={handleSubmit}
          className="space-y-4"
        >
          <Button type="submit" className="w-full" disabled={isSubmitting}>
            {isSubmitting ? 'Verifying...' : 'Verify email address'}
          </Button>
        </form>
      )}
      <p className="text-center text-sm">
        <AuthLink to={user ? '/' : '/login'}>{user ? 'Return to kinet' : 'Back to sign in'}</AuthLink>
      </p>
    </AuthCard>
  );
}
