import { AlertCircle, CheckCircle2, RotateCcw, Save, ShieldCheck } from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Label } from '@/components/ui/label';
import { Skeleton } from '@/components/ui/skeleton';
import { Switch } from '@/components/ui/switch';
import { WorkspaceViewHeader, useDelayedPending } from '@/shared/DesignPrimitives';
import { getErrorMessage, getTenantSettings, updateTenantSettings } from '@/shared/api';
import { useReadOnly } from '../readOnly';

/** Props for {@link SecuritySettingsView}. */
export interface SecuritySettingsViewProps {
  /** Optional callback to return to the active ticket queue. */
  onBackToActive?: () => void;
}

/**
 * Admin-only Operator Workbench view for managing tenant-wide security policy,
 * including mandatory TOTP multi-factor authentication. Renders read-only when
 * a super administrator is browsing the tenant.
 */
export function SecuritySettingsView({ onBackToActive }: SecuritySettingsViewProps) {
  const idPrefix = useId();
  const readOnly = useReadOnly();
  const mountedRef = useRef(true);
  const requestSeqRef = useRef(0);

  const [requireMfa, setRequireMfa] = useState(false);
  const [savedRequireMfa, setSavedRequireMfa] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const showLoading = useDelayedPending(loading && !loaded);

  const fetchSettings = useCallback(async () => {
    const seq = ++requestSeqRef.current;
    setLoading(true);
    setLoadError(null);
    try {
      const settings = await getTenantSettings();
      if (!mountedRef.current || seq !== requestSeqRef.current) {
        return;
      }
      const nextValue = Boolean(settings.require_mfa);
      setRequireMfa(nextValue);
      setSavedRequireMfa(nextValue);
      setLoaded(true);
    } catch (error) {
      if (!mountedRef.current || seq !== requestSeqRef.current) {
        return;
      }
      setLoadError(getErrorMessage(error, 'Failed to load security settings.'));
    } finally {
      if (mountedRef.current && seq === requestSeqRef.current) {
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    void fetchSettings();
    return () => {
      mountedRef.current = false;
      requestSeqRef.current += 1;
    };
  }, [fetchSettings]);

  async function handleSave(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (readOnly || saving || loading || requireMfa === savedRequireMfa) {
      return;
    }

    setSaving(true);
    setSaveError(null);
    setStatusMessage(null);
    try {
      const updated = await updateTenantSettings({ require_mfa: requireMfa });
      if (!mountedRef.current) {
        return;
      }
      const nextValue = Boolean(updated.require_mfa);
      setRequireMfa(nextValue);
      setSavedRequireMfa(nextValue);
      setStatusMessage(
        nextValue
          ? 'Tenant MFA enforcement enabled. Members without an authenticator app will be prompted to enroll at their next sign-in.'
          : 'Tenant MFA enforcement disabled.',
      );
    } catch (error) {
      if (!mountedRef.current) {
        return;
      }
      setSaveError(getErrorMessage(error, 'Failed to save security settings.'));
    } finally {
      if (mountedRef.current) {
        setSaving(false);
      }
    }
  }

  const switchId = `${idPrefix}-require-mfa`;
  const descriptionId = `${idPrefix}-require-mfa-desc`;

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Security">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader title="Security" onBack={onBackToActive} />
      </Card>

      {statusMessage && (
        <Alert
          role="status"
          aria-live="polite"
          className="items-center border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
        >
          <CheckCircle2 aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{statusMessage}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setStatusMessage(null)}
            >
              Dismiss
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {saveError && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{saveError}</AlertDescription>
        </Alert>
      )}

      {loadError && !loaded ? (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{loadError}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => void fetchSettings()}
            >
              <RotateCcw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Retry</span>
            </Button>
          </AlertDescription>
        </Alert>
      ) : showLoading ? (
        <Card
          role="status"
          aria-busy="true"
          aria-label="Loading security settings"
          className="gap-4 p-5"
        >
          <Skeleton className="h-6 w-56" />
          <Skeleton className="h-14 w-full" />
        </Card>
      ) : !loaded ? null : (
        <Card className="gap-5 py-5">
          <CardHeader className="gap-1 px-5 py-0">
            <CardTitle className="flex items-center gap-2 text-base font-semibold text-foreground">
              <ShieldCheck
                className="size-4 shrink-0 text-muted-foreground"
                aria-hidden="true"
                focusable="false"
              />
              <span>Multi-factor authentication</span>
            </CardTitle>
            <CardDescription>
              Control tenant-wide TOTP authenticator app requirements for password sign-in.
            </CardDescription>
          </CardHeader>

          <CardContent className="flex flex-col gap-5 px-5 py-0">
            <form
              aria-label="Security settings"
              className="flex flex-col gap-5"
              onSubmit={(event) => void handleSave(event)}
            >
              <div className="flex flex-col gap-2 rounded-[var(--radius-control)] border border-border bg-muted/30 p-4">
                <div className="flex items-center justify-between gap-4">
                  <Label
                    htmlFor={switchId}
                    className="text-sm font-semibold text-foreground"
                  >
                    Require multi-factor authentication
                  </Label>
                  <Switch
                    id={switchId}
                    checked={requireMfa}
                    disabled={readOnly || saving || loading}
                    aria-describedby={descriptionId}
                    onCheckedChange={(checked) => {
                      setRequireMfa(checked);
                      setSaveError(null);
                      setStatusMessage(null);
                    }}
                  />
                </div>
                <p id={descriptionId} className="text-xs leading-relaxed text-muted-foreground">
                  When enabled, every tenant member without a registered authenticator app will be
                  prompted to set one up at their next password sign-in, and members cannot disable
                  MFA on their Profile. Existing active sessions remain signed in.
                </p>
              </div>

              {readOnly ? (
                <p className="text-xs text-muted-foreground">
                  Read-only view: changes to tenant security settings are disabled while browsing as
                  a super administrator.
                </p>
              ) : (
                <div className="flex items-center border-t border-border pt-4">
                  <Button
                    type="submit"
                    disabled={saving || requireMfa === savedRequireMfa}
                    className="min-w-28"
                  >
                    <Save className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>{saving ? 'Saving...' : 'Save'}</span>
                  </Button>
                </div>
              )}
            </form>
          </CardContent>
        </Card>
      )}
    </section>
  );
}
