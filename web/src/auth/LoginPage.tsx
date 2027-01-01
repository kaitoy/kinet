import { Eye, EyeOff } from 'lucide-react';
import { type FormEvent, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { RetryAlert } from '@/components/ui/retry-alert';
import { ApiClientError } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import type { TotpChallengeResponse } from '@/shared/types';
import { AuthCard, AuthLink } from './AuthCard';
import { PENDING_LOGOUT_MESSAGE, useAuth } from './AuthContext';
import { readLastTenant } from './lastTenant';
import { TotpStep } from './TotpStep';
import { useLoginOptions } from './useLoginOptions';

/**
 * Unauthenticated sign-in view adopting the calm `portal` workspace sub-theme.
 *
 * Supports both single-step password sign-in and two-step TOTP enrollment/verification
 * challenges returned by `POST /api/v1/auth/login`.
 */
export default function LoginPage() {
  useWorkspaceTheme('portal');

  const { login, pendingLogout, logoutError, retryLogout } = useAuth();
  const loginOptions = useLoginOptions();
  const [tenant, setTenant] = useState(readLastTenant);
  /** Tenant fixed by the subdomain this page was opened at. */
  const hostTenant = loginOptions?.tenant ?? null;
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [emailError, setEmailError] = useState<string | null>(null);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [isRetryingLogout, setIsRetryingLogout] = useState(false);

  /** Pending second sign-in step, with the tenant the password step signed in to. */
  const [totpStep, setTotpStep] = useState<{
    challenge: TotpChallengeResponse;
    tenant: string;
  } | null>(null);

  const emailRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!totpStep) {
      document.title = 'Sign In | kinet';
    }
  }, [totpStep]);

  function returnToPasswordStep(nextError: string | null) {
    setTotpStep(null);
    setPassword('');
    setSubmitError(nextError);
  }

  function validateEmailField(value: string): string | null {
    const trimmed = value.trim();
    if (!trimmed) {
      return 'Enter your email address.';
    }
    if (!trimmed.includes('@') || /\s/.test(trimmed)) {
      return 'Enter a valid email address.';
    }
    return null;
  }

  function validatePasswordField(value: string): string | null {
    if (!value) {
      return 'Enter your password.';
    }
    return null;
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }

    const nextEmailError = validateEmailField(email);
    const nextPasswordError = validatePasswordField(password);
    setEmailError(nextEmailError);
    setPasswordError(nextPasswordError);
    setSubmitError(null);

    if (nextEmailError) {
      emailRef.current?.focus();
      return;
    }
    if (nextPasswordError) {
      passwordRef.current?.focus();
      return;
    }

    const normalizedTenant = hostTenant ?? tenant.trim().toLowerCase();
    setIsSubmitting(true);
    try {
      const challenge = await login(normalizedTenant, email.trim(), password);
      if (challenge) {
        setTotpStep({ challenge, tenant: normalizedTenant });
      }
    } catch (error) {
      if (error instanceof ApiClientError) {
        if (error.status === 401) {
          setSubmitError('Invalid tenant, email, or password.');
        } else if (error.status === 403) {
          setSubmitError('Your account or tenant is inactive. Contact an administrator.');
        } else {
          setSubmitError(error.message);
        }
      } else {
        setSubmitError('Unable to sign in right now. Please try again.');
      }
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleRetryLogout() {
    if (isRetryingLogout) {
      return;
    }
    setIsRetryingLogout(true);
    try {
      await retryLogout();
    } catch {
      // AuthContext retains the visible warning until server-side sign-out succeeds.
    } finally {
      setIsRetryingLogout(false);
    }
  }

  if (totpStep) {
    return <TotpStep {...totpStep} onExit={returnToPasswordStep} />;
  }

  return (
    <AuthCard
      title="Sign in"
      description={
        hostTenant ? (
          <>
            Enter your email and password to continue to{' '}
            <strong className="font-semibold text-foreground">{hostTenant}</strong>.
          </>
        ) : (
          'Enter your tenant name, email, and password to continue.'
        )
      }
      error={submitError}
    >
      {(pendingLogout || logoutError) && (
        <RetryAlert
          message={logoutError ?? PENDING_LOGOUT_MESSAGE}
          onRetry={isRetryingLogout ? undefined : () => void handleRetryLogout()}
        />
      )}
      <form
        method="post"
        aria-labelledby="auth-heading"
        onSubmit={handleSubmit}
        noValidate
        className="space-y-4"
      >
        {!hostTenant && (
          <div className="space-y-1.5">
            <Label htmlFor="login-tenant">Tenant</Label>
            <Input
              id="login-tenant"
              name="tenant"
              autoComplete="organization"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              enterKeyHint="next"
              aria-describedby="login-tenant-hint"
              className="text-base"
              value={tenant}
              onChange={(event) => {
                setTenant(event.target.value);
                setSubmitError(null);
              }}
            />
            <p id="login-tenant-hint" className="text-xs text-muted-foreground">
              Platform administrators leave this empty.
            </p>
          </div>
        )}

        <div className="space-y-1.5">
          <Label htmlFor="login-email">Email</Label>
          <Input
            ref={emailRef}
            id="login-email"
            name="email"
            type="email"
            inputMode="email"
            autoComplete="username"
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="none"
            enterKeyHint="next"
            required
            aria-invalid={emailError ? 'true' : 'false'}
            aria-describedby={emailError ? 'login-email-error' : undefined}
            className="text-base"
            value={email}
            onChange={(event) => {
              const nextValue = event.target.value;
              setEmail(nextValue);
              setSubmitError(null);
              if (emailError && !validateEmailField(nextValue)) {
                setEmailError(null);
              }
            }}
            onBlur={() => {
              if (email.length > 0) {
                setEmailError(validateEmailField(email));
              }
            }}
          />
          {emailError && (
            <p
              id="login-email-error"
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {emailError}
            </p>
          )}
        </div>

        <div className="space-y-1.5">
          <Label htmlFor="login-password">Password</Label>
          <div className="relative">
            <Input
              ref={passwordRef}
              id="login-password"
              name="password"
              type={showPassword ? 'text' : 'password'}
              autoComplete="current-password"
              enterKeyHint="done"
              required
              aria-invalid={passwordError ? 'true' : 'false'}
              aria-describedby={passwordError ? 'login-password-error' : undefined}
              className="pr-11 text-base"
              value={password}
              onChange={(event) => {
                const nextValue = event.target.value;
                setPassword(nextValue);
                setSubmitError(null);
                if (passwordError && !validatePasswordField(nextValue)) {
                  setPasswordError(null);
                }
              }}
              onBlur={() => {
                if (password.length > 0) {
                  setPasswordError(validatePasswordField(password));
                }
              }}
            />
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={showPassword ? 'Hide password' : 'Show password'}
              aria-pressed={showPassword}
              aria-controls="login-password"
              onClick={() => setShowPassword((prev) => !prev)}
              className="absolute inset-y-0 end-0 h-[var(--control-height)] w-[var(--control-height)] text-muted-foreground hover:bg-transparent hover:text-foreground"
            >
              {showPassword ? (
                <EyeOff className="size-4" aria-hidden="true" focusable="false" />
              ) : (
                <Eye className="size-4" aria-hidden="true" focusable="false" />
              )}
            </Button>
          </div>
          {passwordError && (
            <p
              id="login-password-error"
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {passwordError}
            </p>
          )}
        </div>

        <Button type="submit" className="w-full" disabled={isSubmitting}>
          {isSubmitting ? 'Signing in...' : 'Sign In'}
        </Button>
      </form>

      {loginOptions?.signup && (
        <p className="text-center text-sm text-muted-foreground">
          New to kinet?{' '}
          <AuthLink to="/signup">Create an account</AuthLink>
        </p>
      )}
    </AuthCard>
  );
}
