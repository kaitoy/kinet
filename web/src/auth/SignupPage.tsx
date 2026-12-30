import { type FormEvent, useCallback, useEffect, useRef, useState } from 'react';
import { Navigate } from 'react-router-dom';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { apiFetch } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import type { SignupRequest } from '@/shared/types';
import { AuthCard, AuthLink } from './AuthCard';
import {
  CaptchaWidget,
  type CaptchaWidgetHandle,
  isInvisibleCaptcha,
} from './CaptchaWidget';
import { signupErrorMessage } from './signupError';
import { useLoginOptions } from './useLoginOptions';

type SignupFormFields = Pick<SignupRequest, 'organization_name' | 'display_name' | 'email'>;

const EMPTY_FORM: SignupFormFields = {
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
  const [form, setForm] = useState<SignupFormFields>(EMPTY_FORM);
  const [sentTo, setSentTo] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [captchaError, setCaptchaError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [captchaToken, setCaptchaToken] = useState<string | null>(null);
  const captchaRef = useRef<CaptchaWidgetHandle | null>(null);

  const captchaConfig = loginOptions?.captcha ?? null;
  const requiresVisibleCaptcha = captchaConfig !== null && !isInvisibleCaptcha(captchaConfig);

  useEffect(() => {
    document.title = 'Create an account | kinet';
  }, []);

  const handleCaptchaTokenChange = useCallback((token: string | null) => {
    setCaptchaToken(token);
    if (token) {
      setSubmitError(null);
      setCaptchaError(null);
    }
  }, []);

  const handleCaptchaError = useCallback((message: string) => {
    setCaptchaError(message);
  }, []);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting || loginOptions === null || (requiresVisibleCaptcha && !captchaToken)) {
      return;
    }
    setSubmitError(null);
    setIsSubmitting(true);
    try {
      let tokenToSend: string | undefined;
      if (captchaConfig) {
        if (isInvisibleCaptcha(captchaConfig)) {
          setCaptchaError(null);
          try {
            if (!captchaRef.current) {
              throw new Error('CAPTCHA verification is not ready yet. Please try again.');
            }
            tokenToSend = await captchaRef.current.execute();
          } catch (err) {
            setSubmitError(
              err instanceof Error && err.message
                ? err.message
                : 'CAPTCHA verification failed. Please try again.',
            );
            return;
          }
        } else {
          tokenToSend = captchaToken ?? undefined;
        }
      }

      const email = form.email.trim();
      const payload: SignupRequest = tokenToSend
        ? { ...form, email, captcha_token: tokenToSend }
        : { ...form, email };

      await apiFetch<void>('/api/v1/auth/signup', {
        method: 'POST',
        body: JSON.stringify(payload),
      });
      setSentTo(email);
    } catch (error) {
      setSubmitError(signupErrorMessage(error));
      if (requiresVisibleCaptcha) {
        captchaRef.current?.reset();
      }
    } finally {
      setIsSubmitting(false);
    }
  }

  /** Binds one form field to its input. */
  function field(name: keyof SignupFormFields) {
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
        <Button
          type="button"
          variant="outline"
          className="w-full"
          onClick={() => {
            setSentTo(null);
            setCaptchaToken(null);
          }}
        >
          Use a different email
        </Button>
      </AuthCard>
    );
  }

  return (
    <AuthCard
      title="Create an account"
      description="Set up a workspace for your organization. You become its administrator."
      error={submitError ?? captchaError}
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
        {captchaConfig && (
          <CaptchaWidget
            ref={captchaRef}
            config={captchaConfig}
            onTokenChange={handleCaptchaTokenChange}
            onError={handleCaptchaError}
          />
        )}
        <Button
          type="submit"
          className="w-full"
          disabled={isSubmitting || loginOptions === null || (requiresVisibleCaptcha && !captchaToken)}
        >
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
