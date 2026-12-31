import { AlertCircle, CheckCircle2, Info, ShieldCheck } from 'lucide-react';
import { type FormEvent, type JSX, useId, useRef, useState } from 'react';
import { useAuth } from '@/auth/AuthContext';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { cn } from '@/lib/utils';
import { PasswordInputWithToggle } from './PasswordFields';
import {
  ApiClientError,
  getSessionEpoch,
  updateCurrentUser,
  updateMyTotp,
} from './api';
import { useAsyncAction } from './useAsyncAction';

const ENFORCED_BADGE_CLASS =
  'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]';
const ENABLED_BADGE_CLASS =
  'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]';
const PENDING_BADGE_CLASS =
  'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]';
const DISABLED_BADGE_CLASS = 'border-border bg-muted text-muted-foreground';

const INFO_ALERT_CLASS =
  'border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)] [&>svg]:text-[var(--color-info-fg)] *:data-[slot=alert-description]:text-[var(--color-info-fg)]';
const STATUS_ALERT_CLASS =
  'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]';
const DISABLE_BUTTON_CLASS =
  'self-start border-[var(--color-critical-border)] text-[var(--color-critical-fg)] hover:border-destructive hover:bg-[var(--color-critical-bg)] hover:text-[var(--color-critical-fg)]';

/**
 * Self-service TOTP two-factor authentication card rendered inside {@link ProfileView}.
 * Displays organization enforcement when `totp_required_by_tenant` is enabled, or lets
 * the signed-in user enable/disable MFA with current-password confirmation.
 * Zero PowerSync/WASM imports.
 */
export function TwoFactorCard(): JSX.Element | null {
  const { user, refreshProfile } = useAuth();
  const id = useId();
  const headingId = `${id}-heading`;
  const currentId = `${id}-current`;
  const enforcementHeadingId = `${id}-enforcement`;
  const currentRef = useRef<HTMLInputElement | null>(null);

  const [currentPassword, setCurrentPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [currentError, setCurrentError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const { run, pending: saving, error: submitError } = useAsyncAction();

  if (!user) {
    return null;
  }

  const requiredByTenant = Boolean(user.totp_required_by_tenant);
  const enabled = Boolean(user.totp_enabled);
  const enrolled = Boolean(user.totp_enrolled);
  const effectiveEnabled = enabled || requiredByTenant;

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving || requiredByTenant) {
      return;
    }
    const nextCurrentError = currentPassword ? null : 'Enter your current password.';
    setCurrentError(nextCurrentError);
    setStatusMessage(null);
    if (nextCurrentError) {
      currentRef.current?.focus();
      return;
    }

    const epoch = getSessionEpoch();
    const nextEnabled = !enabled;
    let nextStatus = '';

    const ok = await run(
      async () => {
        try {
          const updated = await updateMyTotp(nextEnabled, currentPassword);
          if (epoch !== getSessionEpoch()) {
            return;
          }
          updateCurrentUser(
            {
              totp_enabled: updated.totp_enabled,
              totp_enrolled: updated.totp_enrolled,
              totp_required_by_tenant: updated.totp_required_by_tenant,
            },
            epoch,
          );
          if (nextEnabled) {
            nextStatus = updated.totp_enrolled
              ? 'Two-factor authentication enabled.'
              : 'Two-factor authentication enabled. You will set up your authenticator app at your next sign-in.';
          } else {
            nextStatus =
              'Two-factor authentication disabled. Remembered devices have been cleared.';
          }
        } catch (err) {
          if (
            epoch === getSessionEpoch() &&
            err instanceof ApiClientError &&
            err.status === 409
          ) {
            setCurrentPassword('');
            setShowPassword(false);
            if (typeof refreshProfile === 'function') {
              await refreshProfile().catch(() => undefined);
            }
          }
          throw err;
        }
      },
      nextEnabled
        ? 'Unable to enable two-factor authentication.'
        : 'Unable to disable two-factor authentication.',
    );

    if (ok && epoch === getSessionEpoch()) {
      setCurrentPassword('');
      setShowPassword(false);
      setStatusMessage(nextStatus);
    }
  }

  return (
    <Card
      className="gap-4 py-5"
      aria-labelledby={headingId}
      data-totp-enabled={effectiveEnabled ? 'true' : 'false'}
    >
      <CardHeader className="gap-1 px-5 py-0">
        <CardTitle className="flex flex-wrap items-center gap-2">
          <ShieldCheck
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
            focusable="false"
          />
          <h3 id={headingId} className="text-base font-semibold text-foreground">
            Two-factor authentication
          </h3>
          {requiredByTenant ? (
            <>
              <Badge variant="outline" className={ENFORCED_BADGE_CLASS}>
                Enforced by organization
              </Badge>
              <Badge
                variant="outline"
                className={enrolled ? ENABLED_BADGE_CLASS : PENDING_BADGE_CLASS}
              >
                {enrolled ? 'Enrolled' : 'Pending setup'}
              </Badge>
            </>
          ) : enabled && enrolled ? (
            <Badge variant="outline" className={ENABLED_BADGE_CLASS}>
              Enabled
            </Badge>
          ) : enabled ? (
            <Badge variant="outline" className={PENDING_BADGE_CLASS}>
              Pending setup
            </Badge>
          ) : (
            <Badge variant="outline" className={DISABLED_BADGE_CLASS}>
              Disabled
            </Badge>
          )}
        </CardTitle>
        <CardDescription>
          Protect your account with a 6-digit code from an authenticator app such as Google
          Authenticator, Microsoft Authenticator, or FreeOTP.
        </CardDescription>
      </CardHeader>

      <CardContent className="flex flex-col gap-4 px-5 py-0">
        {submitError && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription>{submitError}</AlertDescription>
          </Alert>
        )}

        {statusMessage && !submitError && (
          <Alert role="status" className={STATUS_ALERT_CLASS}>
            <CheckCircle2 aria-hidden="true" focusable="false" />
            <AlertDescription>{statusMessage}</AlertDescription>
          </Alert>
        )}

        {requiredByTenant ? (
          <Alert role="region" aria-labelledby={enforcementHeadingId} className={INFO_ALERT_CLASS}>
            <Info aria-hidden="true" focusable="false" />
            <AlertTitle id={enforcementHeadingId}>Required by your organization</AlertTitle>
            <AlertDescription>
              <p>
                {enrolled
                  ? 'Two-factor authentication is required by your organization and cannot be disabled. Your authenticator app is registered; if you lose access to your device, contact a tenant administrator to reset 2FA.'
                  : 'Two-factor authentication is required by your organization and cannot be disabled. You will be prompted to scan a QR code and set up an authenticator app at your next sign-in.'}
              </p>
            </AlertDescription>
          </Alert>
        ) : (
          <form
            onSubmit={(event) => void handleSubmit(event)}
            className="flex max-w-md flex-col gap-4"
            noValidate
          >
            <p className="text-sm text-muted-foreground">
              {!enabled
                ? 'Enabling turns on two-factor authentication; you will register your authenticator app (QR code or manual key) at your next sign-in. Your current session stays signed in.'
                : enrolled
                  ? 'Your authenticator app is active. Disabling removes your registered authenticator app and invalidates any remembered devices.'
                  : 'Two-factor authentication is enabled; you will register your authenticator app at your next sign-in. Disabling turns off MFA and invalidates remembered devices.'}
            </p>
            <PasswordInputWithToggle
              id={currentId}
              label="Current password"
              autoComplete="current-password"
              value={currentPassword}
              showPassword={showPassword}
              onToggleShowPassword={() => setShowPassword((prev) => !prev)}
              controlsIds={currentId}
              error={currentError}
              inputRef={currentRef}
              onChange={(value) => {
                setCurrentPassword(value);
                setCurrentError(null);
              }}
            />
            <Button
              type="submit"
              variant={enabled ? 'outline' : 'default'}
              disabled={saving}
              className={cn('self-start', enabled && DISABLE_BUTTON_CLASS)}
            >
              {saving
                ? enabled
                  ? 'Disabling…'
                  : 'Enabling…'
                : enabled
                  ? 'Disable two-factor authentication'
                  : 'Enable two-factor authentication'}
            </Button>
          </form>
        )}
      </CardContent>
    </Card>
  );
}
