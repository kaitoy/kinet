import { Check, Copy } from 'lucide-react';
import { type FormEvent, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { ApiClientError } from '@/shared/api';
import type { TotpChallengeResponse } from '@/shared/types';
import { AuthCard } from './AuthCard';
import { useAuth } from './AuthContext';
import { QrCodeSvg } from './QrCodeSvg';

/** Formats a Base32 TOTP secret into readable 4-character blocks for manual entry. */
function formatSetupKey(secret: string): string {
  return secret
    .replace(/\s+/g, '')
    .replace(/(.{4})/g, '$1 ')
    .trim();
}

/** Props for {@link TotpStep}. */
export interface TotpStepProps {
  /** Pending challenge returned by the password step. */
  challenge: TotpChallengeResponse;
  /** Tenant name the password step signed in to. */
  tenant: string;
  /** Called to return to the password step, with an error to show there if any. */
  onExit: (error: string | null) => void;
}

/** Second sign-in step: enrolls an authenticator app if needed and verifies its 6-digit code. */
export function TotpStep({ challenge, tenant, onExit }: TotpStepProps) {
  const { verifyLoginTotp } = useAuth();
  const [code, setCode] = useState('');
  const [codeError, setCodeError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [rememberDevice, setRememberDevice] = useState(false);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [copied, setCopied] = useState(false);
  const codeRef = useRef<HTMLInputElement>(null);
  const copiedTimerRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    document.title = 'Two-Factor Authentication | kinet';
    codeRef.current?.focus();
    return () => window.clearTimeout(copiedTimerRef.current);
  }, []);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }

    const normalizedCode = code.replace(/\s+/g, '');
    if (!/^\d{6}$/.test(normalizedCode)) {
      setCodeError('Enter a 6-digit verification code.');
      codeRef.current?.focus();
      return;
    }

    setCodeError(null);
    setSubmitError(null);
    setIsSubmitting(true);
    try {
      await verifyLoginTotp(normalizedCode, rememberDevice, tenant);
    } catch (error) {
      if (error instanceof ApiClientError) {
        if (error.status === 401 && error.code === 'totp_challenge_expired') {
          onExit('Your verification session expired. Please sign in again.');
        } else if (error.status === 401) {
          setSubmitError('Invalid verification code. Please try again.');
        } else if (error.status === 403) {
          onExit('Your account or tenant is inactive. Contact an administrator.');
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
    if (!challenge.secret || !navigator.clipboard?.writeText) {
      return;
    }
    try {
      await navigator.clipboard.writeText(challenge.secret);
      window.clearTimeout(copiedTimerRef.current);
      setCopied(true);
      copiedTimerRef.current = window.setTimeout(() => setCopied(false), 2000);
    } catch {
      // Clipboard access can be denied in restricted browser contexts.
    }
  }

  const isEnroll = challenge.mode === 'enroll';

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
      {isEnroll && challenge.otpauth_uri && challenge.secret && (
        <div className="space-y-4">
          <div className="flex justify-center">
            <QrCodeSvg value={challenge.otpauth_uri} label="Authenticator QR code" />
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
                {copied ? (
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
              {formatSetupKey(challenge.secret)}
            </code>
            <span role="status" className="sr-only">
              {copied ? 'Setup key copied to clipboard.' : ''}
            </span>
          </div>
        </div>
      )}

      <form
        method="post"
        aria-labelledby="auth-heading"
        onSubmit={(event) => void handleSubmit(event)}
        noValidate
        className="space-y-4"
      >
        <div className="space-y-1.5">
          <Label htmlFor="login-totp-code">Verification code</Label>
          <p id="login-totp-hint" className="text-xs text-muted-foreground">
            Enter the 6-digit code shown in your authenticator app.
          </p>
          <Input
            ref={codeRef}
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
            aria-invalid={codeError ? 'true' : 'false'}
            aria-describedby={
              codeError ? 'login-totp-hint login-totp-error' : 'login-totp-hint'
            }
            className="font-mono text-base tracking-[0.25em] tabular-nums"
            value={code}
            onChange={(event) => {
              const nextValue = event.target.value;
              setCode(nextValue);
              setSubmitError(null);
              if (codeError && /^\d{6}$/.test(nextValue.replace(/\s+/g, ''))) {
                setCodeError(null);
              }
            }}
          />
          {codeError && (
            <p
              id="login-totp-error"
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {codeError}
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
            onClick={() => onExit(null)}
          >
            Back
          </Button>
        </div>
      </form>
    </AuthCard>
  );
}
