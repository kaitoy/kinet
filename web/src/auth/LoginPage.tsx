import { Check, Copy, Eye, EyeOff } from 'lucide-react';
import { type FormEvent, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { RetryAlert } from '@/components/ui/retry-alert';
import { ApiClientError } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import type { TotpChallengeResponse } from '@/shared/types';
import { AuthCard, AuthLink } from './AuthCard';
import { PENDING_LOGOUT_MESSAGE, useAuth } from './AuthContext';
import { readLastTenant } from './lastTenant';
import { QrCodeSvg } from './QrCodeSvg';
import { useLoginOptions } from './useLoginOptions';

/** Formats a Base32 TOTP secret into readable 4-character blocks for manual entry. */
function formatSetupKey(secret: string): string {
  return secret
    .replace(/\s+/g, '')
    .replace(/(.{4})/g, '$1 ')
    .trim();
}

/**
 * Unauthenticated sign-in view adopting the calm `portal` workspace sub-theme.
 *
 * Supports both single-step password sign-in and two-step TOTP enrollment/verification
 * challenges returned by `POST /api/v1/auth/login`.
 */
export default function LoginPage() {
  useWorkspaceTheme('portal');

  const { login, verifyLoginTotp, pendingLogout, logoutError, retryLogout } = useAuth();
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

  const [totpChallenge, setTotpChallenge] = useState<TotpChallengeResponse | null>(null);
  const [pendingTenant, setPendingTenant] = useState('');
  const [totpCode, setTotpCode] = useState('');
  const [totpError, setTotpError] = useState<string | null>(null);
  const [rememberDevice, setRememberDevice] = useState(false);
  const [copiedSecret, setCopiedSecret] = useState(false);

  const emailRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  const totpInputRef = useRef<HTMLInputElement>(null);
  const copiedTimerRef = useRef<number | null>(null);

  useEffect(() => {
    document.title = totpChallenge ? 'Two-Factor Authentication | kinet' : 'Sign In | kinet';
  }, [totpChallenge]);

  useEffect(() => {
    if (totpChallenge) {
      totpInputRef.current?.focus();
    }
  }, [totpChallenge]);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, []);

  function clearCopiedFeedback() {
    if (copiedTimerRef.current !== null) {
      window.clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = null;
    }
    setCopiedSecret(false);
  }

  function returnToPasswordStep(nextError: string | null) {
    clearCopiedFeedback();
    setTotpChallenge(null);
    setPendingTenant('');
    setTotpCode('');
    setTotpError(null);
    setRememberDevice(false);
    setPassword('');
    setPasswordError(null);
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
      const result = await login(normalizedTenant, email.trim(), password);
      if (result.status === 'totp_required') {
        clearCopiedFeedback();
        setPendingTenant(normalizedTenant);
        setTotpChallenge(result.challenge);
        setTotpCode('');
        setTotpError(null);
        setSubmitError(null);
        setRememberDevice(false);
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

  async function handleTotpSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting || !totpChallenge) {
      return;
    }

    const normalizedCode = totpCode.replace(/\s+/g, '');
    if (!/^\d{6}$/.test(normalizedCode)) {
      setTotpError('Enter a 6-digit verification code.');
      totpInputRef.current?.focus();
      return;
    }

    setTotpError(null);
    setSubmitError(null);
    setIsSubmitting(true);
    try {
      await verifyLoginTotp(normalizedCode, rememberDevice, pendingTenant);
    } catch (error) {
      if (error instanceof ApiClientError) {
        if (error.status === 401 && error.code === 'totp_challenge_expired') {
          returnToPasswordStep('Your verification session expired. Please sign in again.');
        } else if (error.status === 401) {
          setSubmitError('Invalid verification code. Please try again.');
        } else if (error.status === 403) {
          returnToPasswordStep('Your account or tenant is inactive. Contact an administrator.');
        } else {
          setSubmitError(error.message);
        }
      } else {
        setSubmitError('Unable to verify your code right now. Please try again.');
      }
    } finally {
      setIsSubmitting(false);
    }
  }

  async function handleCopySecret() {
    const secret = totpChallenge?.secret;
    if (!secret || !navigator.clipboard?.writeText) {
      return;
    }
    try {
      await navigator.clipboard.writeText(secret);
      clearCopiedFeedback();
      setCopiedSecret(true);
      copiedTimerRef.current = window.setTimeout(() => {
        setCopiedSecret(false);
        copiedTimerRef.current = null;
      }, 2000);
    } catch {
      // Clipboard access can be denied in restricted browser contexts.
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

  if (totpChallenge) {
    const isEnroll = totpChallenge.mode === 'enroll';
    const hasEnrollmentDetails = Boolean(
      isEnroll && totpChallenge.otpauth_uri && totpChallenge.secret,
    );

    return (
      <AuthCard
        title={isEnroll ? 'Set up two-factor authentication' : 'Two-factor authentication'}
        description={
          isEnroll
            ? 'Scan this QR code with your authenticator app (such as Google Authenticator, Microsoft Authenticator, or FreeOTP) or enter the setup key manually, then enter the 6-digit code.'
            : 'Enter the 6-digit verification code from your authenticator app to finish signing in.'
        }
        error={submitError}
      >
        {hasEnrollmentDetails && totpChallenge.otpauth_uri && totpChallenge.secret && (
          <div className="space-y-4">
            <div className="flex justify-center">
              <QrCodeSvg value={totpChallenge.otpauth_uri} label="Authenticator QR code" />
            </div>
            <div className="space-y-2 rounded-[var(--radius-md)] border border-border bg-muted/40 p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-muted-foreground">Manual setup key</span>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => void handleCopySecret()}
                >
                  {copiedSecret ? (
                    <>
                      <Check className="size-3.5" aria-hidden="true" focusable="false" />
                      Copied
                    </>
                  ) : (
                    <>
                      <Copy className="size-3.5" aria-hidden="true" focusable="false" />
                      Copy key
                    </>
                  )}
                </Button>
              </div>
              <code className="block break-all font-mono text-sm font-medium tracking-wider text-foreground select-all">
                {formatSetupKey(totpChallenge.secret)}
              </code>
              <span role="status" className="sr-only">
                {copiedSecret ? 'Setup key copied to clipboard.' : ''}
              </span>
            </div>
          </div>
        )}

        <form
          method="post"
          aria-labelledby="auth-heading"
          onSubmit={handleTotpSubmit}
          noValidate
          className="space-y-4"
        >
          <div className="space-y-1.5">
            <Label htmlFor="login-totp-code">Verification code</Label>
            <p id="login-totp-hint" className="text-xs text-muted-foreground">
              Enter the 6-digit code shown in your authenticator app.
            </p>
            <Input
              ref={totpInputRef}
              id="login-totp-code"
              name="code"
              type="text"
              inputMode="numeric"
              autoComplete="one-time-code"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              enterKeyHint="done"
              maxLength={12}
              required
              aria-invalid={totpError ? 'true' : 'false'}
              aria-describedby={
                totpError ? 'login-totp-hint login-totp-error' : 'login-totp-hint'
              }
              className="font-mono text-base tracking-[0.25em] tabular-nums"
              value={totpCode}
              onChange={(event) => {
                const nextValue = event.target.value;
                setTotpCode(nextValue);
                setSubmitError(null);
                if (totpError && /^\d{6}$/.test(nextValue.replace(/\s+/g, ''))) {
                  setTotpError(null);
                }
              }}
            />
            {totpError && (
              <p
                id="login-totp-error"
                className="text-xs font-medium text-[var(--color-critical-fg)]"
              >
                {totpError}
              </p>
            )}
          </div>

          <div className="flex items-center gap-2.5">
            <Checkbox
              id="login-remember-device"
              checked={rememberDevice}
              onCheckedChange={(checked) => setRememberDevice(checked === true)}
            />
            <Label
              htmlFor="login-remember-device"
              className="cursor-pointer font-normal text-foreground"
            >
              Remember this device for 30 days
            </Label>
          </div>

          <div className="space-y-2.5">
            <Button type="submit" className="w-full" disabled={isSubmitting}>
              {isSubmitting ? 'Verifying...' : 'Verify & Sign In'}
            </Button>
            <Button
              type="button"
              variant="outline"
              className="w-full"
              disabled={isSubmitting}
              onClick={() => returnToPasswordStep(null)}
            >
              Back
            </Button>
          </div>
        </form>
      </AuthCard>
    );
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
