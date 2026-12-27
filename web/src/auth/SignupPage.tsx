import { type FormEvent, useEffect, useState } from 'react';
import { Navigate } from 'react-router-dom';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { apiFetch } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import type { SignupRequest } from '@/shared/types';
import { AuthCard, AuthLink } from './AuthCard';
import { signupErrorMessage } from './signupError';
import { useLoginOptions } from './useLoginOptions';

const EMPTY_FORM: SignupRequest = {
  organization_name: '',
  display_name: '',
  email: '',
};

/**
 * Public sign-up form. The server mails a confirmation link and creates nothing until the link's
 * page ({@link SignupVerifyPage}) completes the sign-up. Where sign-up is not offered, visitors
 * are sent to the sign-in page.
 */
export default function SignupPage() {
  useWorkspaceTheme('portal');

  const loginOptions = useLoginOptions();
  const [form, setForm] = useState(EMPTY_FORM);
  const [sentTo, setSentTo] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  useEffect(() => {
    document.title = 'Create an account | kinet';
  }, []);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }
    setSubmitError(null);
    setIsSubmitting(true);
    try {
      const email = form.email.trim();
      await apiFetch<void>('/api/v1/auth/signup', {
        method: 'POST',
        body: JSON.stringify({ ...form, email }),
      });
      setSentTo(email);
    } catch (error) {
      setSubmitError(signupErrorMessage(error));
    } finally {
      setIsSubmitting(false);
    }
  }

  /** Binds one form field to its input. */
  function field(name: keyof SignupRequest) {
    return {
      id: `signup-${name}`,
      name,
      required: true,
      className: 'text-base',
      value: form[name],
      onChange: (event: { target: { value: string } }) => {
        const { value } = event.target;
        setForm((prev) => ({ ...prev, [name]: value }));
        setSubmitError(null);
      },
    };
  }

  if (loginOptions?.signup === false) {
    return <Navigate to="/login" replace />;
  }

  if (sentTo !== null) {
    return (
      <AuthCard
        title="Check your email"
        description={
          <>
            We sent a confirmation link to{' '}
            <strong className="font-semibold break-all text-foreground">{sentTo}</strong>. Open it
            within 24 hours to choose a password and finish signing up.
          </>
        }
      >
        <Button type="button" variant="outline" className="w-full" onClick={() => setSentTo(null)}>
          Use a different email
        </Button>
      </AuthCard>
    );
  }

  return (
    <AuthCard
      title="Create an account"
      description="Set up a workspace for your organization. You become its administrator."
      error={submitError}
    >
      <form
        method="post"
        aria-labelledby="auth-heading"
        onSubmit={handleSubmit}
        className="space-y-4"
      >
        <div className="space-y-1.5">
          <Label htmlFor="signup-organization_name">Organization name</Label>
          <Input {...field('organization_name')} autoComplete="organization" maxLength={200} />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="signup-display_name">Your name</Label>
          <Input {...field('display_name')} autoComplete="name" maxLength={200} />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="signup-email">Email</Label>
          <Input
            {...field('email')}
            type="email"
            autoComplete="email"
            spellCheck={false}
            autoCapitalize="none"
            maxLength={254}
          />
        </div>
        <Button type="submit" className="w-full" disabled={isSubmitting || loginOptions === null}>
          {isSubmitting ? 'Sending confirmation...' : 'Sign Up'}
        </Button>
      </form>
      <p className="text-center text-sm text-muted-foreground">
        Already have an account?{' '}
        <AuthLink to="/login">Sign in</AuthLink>
      </p>
    </AuthCard>
  );
}
