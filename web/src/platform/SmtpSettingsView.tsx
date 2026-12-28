import { AlertCircle, CheckCircle2, Info, RefreshCw, Save, Send } from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
import { useAuth } from '@/auth/AuthContext';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { Switch } from '@/components/ui/switch';
import { WorkspaceViewHeader, useDelayedPending } from '@/shared/DesignPrimitives';
import { getErrorMessage } from '@/shared/api';
import {
  type SmtpSecurity,
  type SmtpSettingsResponse,
  type UpdateSmtpSettingsRequest,
} from '@/shared/types';
import {
  sendAdminSmtpTestEmail,
  getAdminSmtpSettings,
  updateAdminSmtpSettings,
} from './smtpSettingsApi';

const DEFAULT_SMTP_PORT = 587;

const SMTP_SECURITY_OPTIONS: ReadonlyArray<{ value: SmtpSecurity; label: string }> = [
  { value: 'starttls', label: 'STARTTLS' },
  { value: 'ssl', label: 'SSL/TLS' },
  { value: 'none', label: 'None' },
];

function smtpSecurityRank(security: SmtpSecurity): number {
  switch (security) {
    case 'none':
      return 0;
    case 'starttls':
      return 1;
    case 'ssl':
      return 2;
  }
}

function draftRequiresPasswordReentry(
  settings: SmtpSettingsResponse | null,
  draft: SmtpDraft | null,
): boolean {
  if (!settings || !draft || !settings.password_set) {
    return false;
  }
  if (draft.clearPassword || draft.password.length > 0) {
    return false;
  }
  const hostChanged = (draft.host.trim() || null) !== (settings.host?.trim() || null);
  const portChanged = draft.port.trim() !== String(settings.port);
  const usernameChanged = (draft.username.trim() || null) !== (settings.username?.trim() || null);
  const securityWeakened = smtpSecurityRank(draft.security) < smtpSecurityRank(settings.security);
  return hostChanged || portChanged || usernameChanged || securityWeakened;
}

interface SmtpDraft {
  enabled: boolean;
  host: string;
  port: string;
  security: SmtpSecurity;
  username: string;
  password: string;
  clearPassword: boolean;
  fromEmail: string;
  fromName: string;
}

function draftFromSmtpSettings(settings: SmtpSettingsResponse): SmtpDraft {
  return {
    enabled: settings.enabled,
    host: settings.host ?? '',
    port: String(settings.port ?? DEFAULT_SMTP_PORT),
    security: settings.security,
    username: settings.username ?? '',
    password: '',
    clearPassword: false,
    fromEmail: settings.from_email ?? '',
    fromName: settings.from_name ?? '',
  };
}

/**
 * Super admin platform view for configuring the outbound SMTP relay shared by all tenants and
 * sending self-addressed test emails.
 */
export function SmtpSettingsView() {
  const { user } = useAuth();
  const idPrefix = useId();
  const mountedRef = useRef(true);

  const [settings, setSettings] = useState<SmtpSettingsResponse | null>(null);
  const [draft, setDraft] = useState<SmtpDraft | null>(null);
  const [smtpLoading, setSmtpLoading] = useState(true);
  const [smtpLoadError, setSmtpLoadError] = useState<string | null>(null);
  const [smtpError, setSmtpError] = useState<string | null>(null);
  const [smtpStatus, setSmtpStatus] = useState<string | null>(null);
  const [savingSmtp, setSavingSmtp] = useState(false);
  const [testingSmtp, setTestingSmtp] = useState(false);
  const [smtpReloadTick, setSmtpReloadTick] = useState(0);
  const showSmtpLoading = useDelayedPending(smtpLoading && !draft);
  const smtpAbortRef = useRef<AbortController | null>(null);
  const requiresPasswordReentry = draftRequiresPasswordReentry(settings, draft);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      smtpAbortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    smtpAbortRef.current?.abort();
    const controller = new AbortController();
    smtpAbortRef.current = controller;

    setSmtpLoading(true);
    setSmtpLoadError(null);

    void getAdminSmtpSettings(controller.signal)
      .then((data) => {
        if (controller.signal.aborted || !mountedRef.current) {
          return;
        }
        setSettings(data);
        setDraft(draftFromSmtpSettings(data));
      })
      .catch((err) => {
        if (controller.signal.aborted || !mountedRef.current) {
          return;
        }
        setSmtpLoadError(getErrorMessage(err, 'Failed to load SMTP settings.'));
      })
      .finally(() => {
        if (!controller.signal.aborted && mountedRef.current) {
          setSmtpLoading(false);
        }
      });
  }, [smtpReloadTick]);

  const handleSaveSmtp = useCallback(
    async (event: FormEvent<HTMLFormElement>) => {
      event.preventDefault();
      if (!draft || savingSmtp || testingSmtp) {
        return;
      }

      const trimmedPort = draft.port.trim();
      const parsedPort = Number(trimmedPort);
      if (
        !trimmedPort ||
        !Number.isInteger(parsedPort) ||
        parsedPort < 1 ||
        parsedPort > 65535
      ) {
        setSmtpStatus(null);
        setSmtpError('SMTP port must be a whole number between 1 and 65535.');
        return;
      }

      const payload: UpdateSmtpSettingsRequest = {
        enabled: draft.enabled,
        host: draft.host.trim() || null,
        port: parsedPort,
        security: draft.security,
        username: draft.username.trim() || null,
        from_email: draft.fromEmail.trim() || null,
        from_name: draft.fromName.trim() || null,
      };
      if (draft.clearPassword) {
        payload.password = null;
      } else if (draft.password.length > 0) {
        payload.password = draft.password;
      }

      setSavingSmtp(true);
      setSmtpError(null);
      setSmtpStatus(null);

      try {
        const updated = await updateAdminSmtpSettings(payload);
        if (!mountedRef.current) {
          return;
        }
        setSettings(updated);
        setDraft(draftFromSmtpSettings(updated));
        setSmtpStatus('SMTP settings saved.');
      } catch (err) {
        if (!mountedRef.current) {
          return;
        }
        setSmtpError(getErrorMessage(err, 'Failed to save SMTP settings.'));
      } finally {
        if (mountedRef.current) {
          setSavingSmtp(false);
        }
      }
    },
    [draft, savingSmtp, testingSmtp],
  );

  const handleSendTestEmail = useCallback(async () => {
    if (!settings?.enabled || savingSmtp || testingSmtp) {
      return;
    }
    setTestingSmtp(true);
    setSmtpError(null);
    setSmtpStatus(null);
    try {
      const result = await sendAdminSmtpTestEmail();
      if (!mountedRef.current) {
        return;
      }
      setSmtpStatus(`Test email sent to ${result.sent_to}.`);
    } catch (err) {
      if (!mountedRef.current) {
        return;
      }
      setSmtpError(getErrorMessage(err, 'Failed to send test email.'));
    } finally {
      if (mountedRef.current) {
        setTestingSmtp(false);
      }
    }
  }, [savingSmtp, settings?.enabled, testingSmtp]);

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Email Delivery">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader title="Email Delivery" />
      </Card>

      {smtpStatus && (
        <Alert
          role="status"
          aria-live="polite"
          className="items-center border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)] [&>svg]:text-[var(--color-resolved-fg)] *:data-[slot=alert-description]:text-[var(--color-resolved-fg)]"
        >
          <CheckCircle2 aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{smtpStatus}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setSmtpStatus(null)}
            >
              Dismiss
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {smtpError && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{smtpError}</AlertDescription>
        </Alert>
      )}

      {smtpLoadError && !draft ? (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{smtpLoadError}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setSmtpReloadTick((tick) => tick + 1)}
            >
              <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Retry</span>
            </Button>
          </AlertDescription>
        </Alert>
      ) : showSmtpLoading || !draft || !settings ? (
        <Card className="gap-4 p-5" aria-busy="true" aria-label="Loading SMTP settings">
          <Skeleton className="h-6 w-48" />
          <Skeleton className="h-10 w-full" />
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-10 w-full" />
          </div>
          <Skeleton className="h-10 w-full" />
        </Card>
      ) : (
        <Card className="gap-5 py-5">
          <CardHeader className="gap-1 px-5 py-0">
            <CardTitle className="text-base font-semibold text-foreground">
              Outbound SMTP Relay
            </CardTitle>
            <CardDescription>
              Configure the SMTP server used for outbound ticket notification emails.
            </CardDescription>
          </CardHeader>

          <CardContent className="flex flex-col gap-5 px-5 py-0">
            {!settings.app_base_url_configured && (
              <Alert
                role="note"
                className="border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)] [&>svg]:text-[var(--color-info-fg)] *:data-[slot=alert-description]:text-[var(--color-info-fg)]"
              >
                <Info aria-hidden="true" focusable="false" />
                <AlertDescription>
                  Notification emails will omit direct ticket deep links until{' '}
                  <code className="rounded-[var(--radius-xs)] border border-[var(--color-info-border)] bg-card/60 px-1 py-px font-mono text-xs">
                    APP_BASE_URL
                  </code>{' '}
                  is configured on the server.
                </AlertDescription>
              </Alert>
            )}

            <form
              aria-label="SMTP settings"
              className="flex flex-col gap-5"
              onSubmit={(event) => void handleSaveSmtp(event)}
            >
              <div className="flex items-center justify-between gap-4 rounded-[var(--radius-control)] border border-border bg-[var(--color-surface-subtle)] px-4 py-3">
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <Label htmlFor={`${idPrefix}-smtp-enabled`} className="cursor-pointer font-semibold">
                    Enable email notifications
                  </Label>
                  <p className="text-xs text-muted-foreground">
                    When disabled, no new outbound email deliveries are queued or sent.
                  </p>
                </div>
                <Switch
                  id={`${idPrefix}-smtp-enabled`}
                  checked={draft.enabled}
                  onCheckedChange={(checked) =>
                    setDraft((prev) => (prev ? { ...prev, enabled: checked } : prev))
                  }
                />
              </div>

              <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                <div className="flex flex-col gap-1.5 sm:col-span-2">
                  <Label htmlFor={`${idPrefix}-smtp-host`}>SMTP Host</Label>
                  <Input
                    id={`${idPrefix}-smtp-host`}
                    type="text"
                    placeholder="smtp.example.com"
                    autoComplete="off"
                    value={draft.host}
                    onChange={(event) =>
                      setDraft((prev) =>
                        prev ? { ...prev, host: event.target.value } : prev,
                      )
                    }
                  />
                </div>

                <div className="flex flex-col gap-1.5">
                  <Label htmlFor={`${idPrefix}-smtp-port`}>SMTP Port</Label>
                  <Input
                    id={`${idPrefix}-smtp-port`}
                    type="number"
                    min={1}
                    max={65535}
                    step={1}
                    className="tabular-nums"
                    value={draft.port}
                    onChange={(event) =>
                      setDraft((prev) =>
                        prev ? { ...prev, port: event.target.value } : prev,
                      )
                    }
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <div className="flex flex-col gap-1.5">
                  <Label htmlFor={`${idPrefix}-smtp-security`}>Security</Label>
                  <Select
                    value={draft.security}
                    onValueChange={(value) =>
                      setDraft((prev) =>
                        prev ? { ...prev, security: value as SmtpSecurity } : prev,
                      )
                    }
                  >
                    <SelectTrigger id={`${idPrefix}-smtp-security`} className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      {SMTP_SECURITY_OPTIONS.map((option) => (
                        <SelectItem key={option.value} value={option.value}>
                          {option.label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>

                <div className="flex flex-col gap-1.5">
                  <Label htmlFor={`${idPrefix}-smtp-username`}>SMTP Username</Label>
                  <Input
                    id={`${idPrefix}-smtp-username`}
                    type="text"
                    autoComplete="off"
                    value={draft.username}
                    onChange={(event) =>
                      setDraft((prev) =>
                        prev ? { ...prev, username: event.target.value } : prev,
                      )
                    }
                  />
                </div>
              </div>

              <div className="flex flex-col gap-2">
                <div className="flex flex-col gap-1.5">
                  <Label htmlFor={`${idPrefix}-smtp-password`}>SMTP Password</Label>
                  <Input
                    id={`${idPrefix}-smtp-password`}
                    type="password"
                    autoComplete="new-password"
                    placeholder={settings.password_set ? 'Saved' : ''}
                    disabled={draft.clearPassword}
                    value={draft.password}
                    onChange={(event) =>
                      setDraft((prev) =>
                        prev ? { ...prev, password: event.target.value } : prev,
                      )
                    }
                  />
                  {requiresPasswordReentry && (
                    <p className="text-xs text-[var(--color-warning-fg,var(--color-muted-foreground))]">
                      Changing SMTP host, port, username, or weakening transport security requires
                      re-entering or clearing the saved password.
                    </p>
                  )}
                </div>

                {settings.password_set && (
                  <div className="flex items-center gap-2">
                    <Checkbox
                      id={`${idPrefix}-smtp-clear-password`}
                      checked={draft.clearPassword}
                      onCheckedChange={(checked) => {
                        const shouldClear = checked === true;
                        setDraft((prev) =>
                          prev
                            ? {
                                ...prev,
                                clearPassword: shouldClear,
                                password: shouldClear ? '' : prev.password,
                              }
                            : prev,
                        );
                      }}
                    />
                    <Label
                      htmlFor={`${idPrefix}-smtp-clear-password`}
                      className="cursor-pointer text-xs font-normal text-muted-foreground"
                    >
                      Clear saved password
                    </Label>
                  </div>
                )}
              </div>

              <Separator />

              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <div className="flex flex-col gap-1.5">
                  <Label htmlFor={`${idPrefix}-smtp-from-email`}>From Address</Label>
                  <Input
                    id={`${idPrefix}-smtp-from-email`}
                    type="email"
                    placeholder="kinet@example.com"
                    value={draft.fromEmail}
                    onChange={(event) =>
                      setDraft((prev) =>
                        prev ? { ...prev, fromEmail: event.target.value } : prev,
                      )
                    }
                  />
                </div>

                <div className="flex flex-col gap-1.5">
                  <Label htmlFor={`${idPrefix}-smtp-from-name`}>From Name</Label>
                  <Input
                    id={`${idPrefix}-smtp-from-name`}
                    type="text"
                    placeholder="kinet"
                    value={draft.fromName}
                    onChange={(event) =>
                      setDraft((prev) =>
                        prev ? { ...prev, fromName: event.target.value } : prev,
                      )
                    }
                  />
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    type="submit"
                    disabled={savingSmtp || testingSmtp}
                    className="min-w-32"
                  >
                    <Save className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>{savingSmtp ? 'Saving...' : 'Save Settings'}</span>
                  </Button>

                  <Button
                    type="button"
                    variant="outline"
                    disabled={!settings.enabled || savingSmtp || testingSmtp}
                    onClick={() => void handleSendTestEmail()}
                    className="min-w-36"
                  >
                    <Send className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                    <span>{testingSmtp ? 'Sending...' : 'Send Test Email'}</span>
                  </Button>
                </div>

                <p className="text-xs text-muted-foreground">
                  Test email uses saved settings and sends to{' '}
                  <span className="font-mono text-foreground">
                    {user?.email ?? 'your signed-in email address'}
                  </span>
                  .
                </p>
              </div>
            </form>
          </CardContent>
        </Card>
      )}
    </section>
  );
}
