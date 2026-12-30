import { AlertCircle, CheckCircle2, RefreshCw, Save } from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from 'react';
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
import { Skeleton } from '@/components/ui/skeleton';
import { WorkspaceViewHeader, useDelayedPending } from '@/shared/DesignPrimitives';
import { getErrorMessage } from '@/shared/api';
import type {
  CaptchaProvider,
  CaptchaSettingsResponse,
  RecaptchaMode,
  UpdateCaptchaSettingsRequest,
} from '@/shared/types';
import { getPlatformCaptchaSettings, updatePlatformCaptchaSettings } from './captchaSettingsApi';

const DEFAULT_MIN_SCORE = 0.5;

const CAPTCHA_PROVIDER_OPTIONS: ReadonlyArray<{ value: CaptchaProvider; label: string }> = [
  { value: 'none', label: 'Disabled (None)' },
  { value: 'turnstile', label: 'Cloudflare Turnstile' },
  { value: 'hcaptcha', label: 'hCaptcha' },
  { value: 'recaptcha_enterprise', label: 'Google Cloud reCAPTCHA Enterprise' },
];

const RECAPTCHA_MODE_OPTIONS: ReadonlyArray<{ value: RecaptchaMode; label: string }> = [
  { value: 'checkbox', label: 'Checkbox (visible)' },
  { value: 'score', label: 'Score (invisible)' },
];

interface CaptchaDraft {
  provider: CaptchaProvider;
  siteKey: string;
  secretKey: string;
  clearSecretKey: boolean;
  projectId: string;
  recaptchaMode: RecaptchaMode;
  minScore: string;
}

function draftFromCaptchaSettings(settings: CaptchaSettingsResponse): CaptchaDraft {
  return {
    provider: settings.provider,
    siteKey: settings.site_key ?? '',
    secretKey: '',
    clearSecretKey: false,
    projectId: settings.project_id ?? '',
    recaptchaMode: settings.recaptcha_mode,
    minScore: String(settings.min_score ?? DEFAULT_MIN_SCORE),
  };
}

function draftRequiresSecretReentry(
  settings: CaptchaSettingsResponse | null,
  draft: CaptchaDraft | null,
): boolean {
  if (!settings || !draft || !settings.secret_key_set) {
    return false;
  }
  if (draft.clearSecretKey || draft.secretKey.length > 0) {
    return false;
  }
  const enablingDifferentProvider =
    draft.provider !== 'none' && settings.provider !== draft.provider;
  const changingProjectId =
    (draft.projectId.trim() || null) !== (settings.project_id?.trim() || null);
  return enablingDifferentProvider || changingProjectId;
}

/**
 * Super admin platform view for configuring optional fail-closed CAPTCHA verification on the
 * public self-service sign-up flow.
 */
export function CaptchaSettingsView() {
  const idPrefix = useId();
  const mountedRef = useRef(true);

  const [settings, setSettings] = useState<CaptchaSettingsResponse | null>(null);
  const [draft, setDraft] = useState<CaptchaDraft | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [minScoreInvalid, setMinScoreInvalid] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [reloadTick, setReloadTick] = useState(0);
  const showLoading = useDelayedPending(loading && !draft);
  const abortRef = useRef<AbortController | null>(null);

  const requiresSecretReentry = draftRequiresSecretReentry(settings, draft);
  const isProviderEnabled = draft !== null && draft.provider !== 'none';
  const isRecaptcha = draft?.provider === 'recaptcha_enterprise';
  const isScoreMode = isRecaptcha && draft?.recaptchaMode === 'score';

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      abortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;

    setLoading(true);
    setLoadError(null);

    void getPlatformCaptchaSettings(controller.signal)
      .then((data) => {
        if (controller.signal.aborted || !mountedRef.current) {
          return;
        }
        setSettings(data);
        setDraft(draftFromCaptchaSettings(data));
      })
      .catch((err) => {
        if (controller.signal.aborted || !mountedRef.current) {
          return;
        }
        setLoadError(getErrorMessage(err, 'Failed to load CAPTCHA settings.'));
      })
      .finally(() => {
        if (!controller.signal.aborted && mountedRef.current) {
          setLoading(false);
        }
      });
  }, [reloadTick]);

  const handleSave = useCallback(
    async (event: FormEvent<HTMLFormElement>) => {
      event.preventDefault();
      if (!draft || saving) {
        return;
      }

      setMinScoreInvalid(false);

      let parsedMinScore: number | undefined;
      if (draft.provider === 'recaptcha_enterprise' && draft.recaptchaMode === 'score') {
        const trimmed = draft.minScore.trim();
        const score = Number(trimmed);
        if (!trimmed || !Number.isFinite(score) || score < 0 || score > 1) {
          setStatusMessage(null);
          setMinScoreInvalid(true);
          setSaveError('Minimum score must be a number between 0.0 and 1.0.');
          return;
        }
        parsedMinScore = score;
      }

      const payload: UpdateCaptchaSettingsRequest = {
        provider: draft.provider,
      };
      if (draft.provider !== 'none') {
        payload.site_key = draft.siteKey.trim() || null;
      }
      if (draft.provider === 'recaptcha_enterprise') {
        payload.project_id = draft.projectId.trim() || null;
        payload.recaptcha_mode = draft.recaptchaMode;
        if (parsedMinScore !== undefined) {
          payload.min_score = parsedMinScore;
        }
      }
      if (draft.clearSecretKey) {
        payload.secret_key = null;
      } else if (draft.secretKey.length > 0) {
        payload.secret_key = draft.secretKey;
      }

      setSaving(true);
      setSaveError(null);
      setStatusMessage(null);

      try {
        const updated = await updatePlatformCaptchaSettings(payload);
        if (!mountedRef.current) {
          return;
        }
        setSettings(updated);
        setDraft(draftFromCaptchaSettings(updated));
        setStatusMessage('CAPTCHA settings saved.');
      } catch (err) {
        if (!mountedRef.current) {
          return;
        }
        setSaveError(getErrorMessage(err, 'Failed to save CAPTCHA settings.'));
      } finally {
        if (mountedRef.current) {
          setSaving(false);
        }
      }
    },
    [draft, saving],
  );

  const secretLabel = isRecaptcha ? 'Google Cloud API Key' : 'Secret Key';
  const secretHintId = `${idPrefix}-captcha-secret-hint`;
  const minScoreHintId = `${idPrefix}-captcha-min-score-hint`;

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Sign-up CAPTCHA">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader title="Sign-up CAPTCHA" />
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

      {loadError && !draft ? (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
            <span>{loadError}</span>
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setReloadTick((tick) => tick + 1)}
            >
              <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Retry</span>
            </Button>
          </AlertDescription>
        </Alert>
      ) : showLoading || !draft || !settings ? (
        <Card className="gap-4 p-5" aria-busy="true" aria-label="Loading CAPTCHA settings">
          <Skeleton className="h-6 w-48" />
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </Card>
      ) : (
        <Card className="gap-5 py-5">
          <CardHeader className="gap-1 px-5 py-0">
            <CardTitle className="text-base font-semibold text-foreground">
              Self-Service Sign-Up Verification
            </CardTitle>
            <CardDescription>
              Protect public workspace sign-up against automated abuse with fail-closed CAPTCHA
              verification.
            </CardDescription>
          </CardHeader>

          <CardContent className="flex flex-col gap-5 px-5 py-0">
            <form
              aria-label="Sign-up CAPTCHA settings"
              noValidate
              className="flex flex-col gap-5"
              onSubmit={(event) => void handleSave(event)}
            >
              <div className="flex flex-col gap-1.5">
                <Label htmlFor={`${idPrefix}-captcha-provider`}>CAPTCHA Provider</Label>
                <Select
                  value={draft.provider}
                  onValueChange={(value) => {
                    const nextProvider = value as CaptchaProvider;
                    setSaveError(null);
                    setMinScoreInvalid(false);
                    setDraft((prev) =>
                      prev
                        ? {
                            ...prev,
                            provider: nextProvider,
                            clearSecretKey: nextProvider === 'none' ? prev.clearSecretKey : false,
                          }
                        : prev,
                    );
                  }}
                >
                  <SelectTrigger id={`${idPrefix}-captcha-provider`} className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {CAPTCHA_PROVIDER_OPTIONS.map((option) => (
                      <SelectItem key={option.value} value={option.value}>
                        {option.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              {isProviderEnabled && (
                <>
                  <div className="flex flex-col gap-1.5">
                    <Label htmlFor={`${idPrefix}-captcha-site-key`}>Site Key</Label>
                    <Input
                      id={`${idPrefix}-captcha-site-key`}
                      type="text"
                      autoComplete="off"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      maxLength={512}
                      value={draft.siteKey}
                      onChange={(event) => {
                        setSaveError(null);
                        setDraft((prev) =>
                          prev ? { ...prev, siteKey: event.target.value } : prev,
                        );
                      }}
                    />
                  </div>

                  {isRecaptcha && (
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <div className="flex flex-col gap-1.5">
                        <Label htmlFor={`${idPrefix}-captcha-project-id`}>
                          Google Cloud Project ID
                        </Label>
                        <Input
                          id={`${idPrefix}-captcha-project-id`}
                          type="text"
                          autoComplete="off"
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                          maxLength={256}
                          value={draft.projectId}
                          onChange={(event) => {
                            setSaveError(null);
                            setDraft((prev) =>
                              prev ? { ...prev, projectId: event.target.value } : prev,
                            );
                          }}
                        />
                      </div>

                      <div className="flex flex-col gap-1.5">
                        <Label htmlFor={`${idPrefix}-captcha-recaptcha-mode`}>
                          Verification Mode
                        </Label>
                        <Select
                          value={draft.recaptchaMode}
                          onValueChange={(value) => {
                            setSaveError(null);
                            setMinScoreInvalid(false);
                            setDraft((prev) =>
                              prev
                                ? { ...prev, recaptchaMode: value as RecaptchaMode }
                                : prev,
                            );
                          }}
                        >
                          <SelectTrigger
                            id={`${idPrefix}-captcha-recaptcha-mode`}
                            className="w-full"
                          >
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            {RECAPTCHA_MODE_OPTIONS.map((option) => (
                              <SelectItem key={option.value} value={option.value}>
                                {option.label}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </div>
                    </div>
                  )}

                  {isScoreMode && (
                    <div className="flex flex-col gap-1.5">
                      <Label htmlFor={`${idPrefix}-captcha-min-score`}>Minimum Score</Label>
                      <Input
                        id={`${idPrefix}-captcha-min-score`}
                        type="number"
                        inputMode="decimal"
                        min={0}
                        max={1}
                        step={0.1}
                        aria-invalid={minScoreInvalid || undefined}
                        aria-describedby={minScoreHintId}
                        className="tabular-nums"
                        value={draft.minScore}
                        onChange={(event) => {
                          setSaveError(null);
                          setMinScoreInvalid(false);
                          setDraft((prev) =>
                            prev ? { ...prev, minScore: event.target.value } : prev,
                          );
                        }}
                      />
                      <p id={minScoreHintId} className="text-xs text-muted-foreground">
                        Assessments scoring below this threshold (0.0–1.0, default 0.5) are
                        rejected.
                      </p>
                    </div>
                  )}

                  <div className="flex flex-col gap-1.5">
                    <Label htmlFor={`${idPrefix}-captcha-secret-key`}>{secretLabel}</Label>
                    <Input
                      id={`${idPrefix}-captcha-secret-key`}
                      type="password"
                      autoComplete="new-password"
                      placeholder={settings.secret_key_set ? 'Saved' : ''}
                      disabled={draft.clearSecretKey}
                      aria-describedby={requiresSecretReentry ? secretHintId : undefined}
                      value={draft.secretKey}
                      onChange={(event) => {
                        setSaveError(null);
                        setDraft((prev) =>
                          prev ? { ...prev, secretKey: event.target.value } : prev,
                        );
                      }}
                    />
                    {requiresSecretReentry && (
                      <p id={secretHintId} className="text-xs text-[var(--color-waiting-fg)]">
                        Switching providers or changing the reCAPTCHA project ID requires entering a
                        new secret key.
                      </p>
                    )}
                  </div>
                </>
              )}

              {settings.secret_key_set && !isProviderEnabled && (
                <div className="flex items-center gap-2">
                  <Checkbox
                    id={`${idPrefix}-captcha-clear-secret`}
                    checked={draft.clearSecretKey}
                    onCheckedChange={(checked) => {
                      const shouldClear = checked === true;
                      setDraft((prev) =>
                        prev
                          ? {
                              ...prev,
                              clearSecretKey: shouldClear,
                              secretKey: shouldClear ? '' : prev.secretKey,
                            }
                          : prev,
                      );
                    }}
                  />
                  <Label
                    htmlFor={`${idPrefix}-captcha-clear-secret`}
                    className="cursor-pointer text-xs font-normal text-muted-foreground"
                  >
                    Clear saved secret key
                  </Label>
                </div>
              )}

              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-4">
                <Button type="submit" disabled={saving} className="min-w-32">
                  <Save className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                  <span>{saving ? 'Saving...' : 'Save Settings'}</span>
                </Button>
                <p className="text-xs text-muted-foreground">
                  Secret keys are encrypted at rest and never sent back to the browser.
                </p>
              </div>
            </form>
          </CardContent>
        </Card>
      )}
    </section>
  );
}
