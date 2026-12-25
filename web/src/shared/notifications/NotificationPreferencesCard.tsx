import { AlertCircle, Info, Mail, RefreshCw } from 'lucide-react';
import { useCallback, useEffect, useId, useRef, useState, type JSX } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { Switch } from '@/components/ui/switch';
import { getErrorMessage, getSessionEpoch, subscribeAuthSession } from '@/shared/api';
import type { NotificationPreferencesResponse, NotificationType } from '@/shared/types';
import { getNotificationPreferences, updateNotificationPreferences } from './api';
import { NOTIFICATION_TYPE_DESCRIPTIONS, NOTIFICATION_TYPE_LABELS } from './format';

/**
 * Self-service email notification preference toggles rendered inside {@link ProfileView}.
 * Loads role-allowed notification types from `GET /api/v1/notifications/preferences` and
 * persists per-event changes via `PATCH /api/v1/notifications/preferences` with optimistic
 * updates and rollback on error. Zero PowerSync/WASM imports.
 */
export function NotificationPreferencesCard(): JSX.Element {
  const headingId = useId();
  const [preferences, setPreferences] = useState<NotificationPreferencesResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [pendingTypes, setPendingTypes] = useState<ReadonlySet<NotificationType>>(() => new Set());
  const [reloadTick, setReloadTick] = useState(0);

  const mountedRef = useRef(true);
  const abortRef = useRef<AbortController | null>(null);
  const lastEpochRef = useRef(getSessionEpoch());
  const pendingRef = useRef<Set<NotificationType>>(new Set());

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      abortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    return subscribeAuthSession(() => {
      const currentEpoch = getSessionEpoch();
      if (currentEpoch !== lastEpochRef.current) {
        lastEpochRef.current = currentEpoch;
        pendingRef.current.clear();
        setPreferences(null);
        setLoadError(null);
        setUpdateError(null);
        setPendingTypes(new Set());
        setReloadTick((tick) => tick + 1);
      }
    });
  }, []);

  useEffect(() => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const requestEpoch = getSessionEpoch();

    setLoading(true);
    setLoadError(null);

    void getNotificationPreferences(controller.signal)
      .then((data) => {
        if (controller.signal.aborted || !mountedRef.current || requestEpoch !== getSessionEpoch()) {
          return;
        }
        setPreferences(data);
      })
      .catch((err) => {
        if (
          controller.signal.aborted ||
          !mountedRef.current ||
          requestEpoch !== getSessionEpoch() ||
          (err instanceof Error && err.name === 'AbortError')
        ) {
          return;
        }
        setLoadError(getErrorMessage(err, 'Unable to load email notification preferences.'));
      })
      .finally(() => {
        if (!controller.signal.aborted && mountedRef.current && requestEpoch === getSessionEpoch()) {
          setLoading(false);
        }
      });
  }, [reloadTick]);

  const handleToggle = useCallback(
    async (notificationType: NotificationType, nextEnabled: boolean) => {
      if (!preferences || pendingRef.current.has(notificationType)) {
        return;
      }

      const targetItem = preferences.items.find((item) => item.notification_type === notificationType);
      if (!targetItem) {
        return;
      }

      const previousEnabled = targetItem.email_enabled;
      const requestEpoch = getSessionEpoch();

      setUpdateError(null);
      pendingRef.current.add(notificationType);
      setPendingTypes(new Set(pendingRef.current));
      setPreferences((prev) =>
        prev
          ? {
              ...prev,
              items: prev.items.map((item) =>
                item.notification_type === notificationType
                  ? { ...item, email_enabled: nextEnabled }
                  : item,
              ),
            }
          : prev,
      );

      try {
        const updated = await updateNotificationPreferences([
          { notification_type: notificationType, email_enabled: nextEnabled },
        ]);
        if (!mountedRef.current || requestEpoch !== getSessionEpoch()) {
          return;
        }
        pendingRef.current.delete(notificationType);
        setPreferences((prev) => {
          if (!prev) {
            return updated;
          }
          const prevByType = new Map(prev.items.map((item) => [item.notification_type, item]));
          return {
            email_delivery_enabled: updated.email_delivery_enabled,
            items: updated.items.map((item) =>
              pendingRef.current.has(item.notification_type)
                ? (prevByType.get(item.notification_type) ?? item)
                : item,
            ),
          };
        });
      } catch (err) {
        if (!mountedRef.current || requestEpoch !== getSessionEpoch()) {
          return;
        }
        setPreferences((prev) =>
          prev
            ? {
                ...prev,
                items: prev.items.map((item) =>
                  item.notification_type === notificationType
                    ? { ...item, email_enabled: previousEnabled }
                    : item,
                ),
              }
            : prev,
        );
        setUpdateError(getErrorMessage(err, 'Unable to update email notification preference.'));
      } finally {
        if (mountedRef.current && requestEpoch === getSessionEpoch()) {
          pendingRef.current.delete(notificationType);
          setPendingTypes(new Set(pendingRef.current));
        }
      }
    },
    [preferences],
  );

  return (
    <Card className="gap-4 py-5" aria-labelledby={headingId}>
      <CardHeader className="gap-1 px-5 py-0">
        <CardTitle className="flex items-center gap-2">
          <Mail className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" focusable="false" />
          <h3 id={headingId} className="text-base font-semibold text-foreground">
            Email Notifications
          </h3>
        </CardTitle>
        <CardDescription>
          Choose which ticket events send email notifications to your address.
        </CardDescription>
      </CardHeader>

      <CardContent className="flex flex-col gap-3 px-5 py-0">
        {loading && !preferences ? (
          <div className="flex flex-col gap-3" aria-busy="true" aria-label="Loading email preferences">
            <Skeleton className="h-12 w-full" />
            <Skeleton className="h-12 w-full" />
            <Skeleton className="h-12 w-full" />
          </div>
        ) : loadError && !preferences ? (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-2">
              <span>{loadError}</span>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => setReloadTick((tick) => tick + 1)}
              >
                <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>Retry</span>
              </Button>
            </AlertDescription>
          </Alert>
        ) : preferences ? (
          <>
            {!preferences.email_delivery_enabled && (
              <Alert
                role="status"
                className="border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)] [&>svg]:text-[var(--color-info-fg)] *:data-[slot=alert-description]:text-[var(--color-info-fg)]"
              >
                <Info aria-hidden="true" focusable="false" />
                <AlertDescription>
                  Outbound email delivery is currently disabled by an administrator. Your
                  preferences are saved and will take effect when delivery is enabled.
                </AlertDescription>
              </Alert>
            )}

            {updateError && (
              <Alert variant="destructive">
                <AlertCircle aria-hidden="true" focusable="false" />
                <AlertDescription>{updateError}</AlertDescription>
              </Alert>
            )}

            <ul className="flex flex-col divide-y divide-border rounded-[var(--radius-control)] border border-border">
              {preferences.items.map((item) => {
                const switchId = `${headingId}-${item.notification_type}`;
                const descId = `${switchId}-desc`;
                const isPending = pendingTypes.has(item.notification_type);
                const label = NOTIFICATION_TYPE_LABELS[item.notification_type] ?? item.notification_type;
                const description = NOTIFICATION_TYPE_DESCRIPTIONS[item.notification_type] ?? '';

                return (
                  <li
                    key={item.notification_type}
                    className="flex items-center justify-between gap-4 px-4 py-3"
                  >
                    <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <label
                        htmlFor={switchId}
                        className="cursor-pointer text-sm font-semibold text-foreground"
                      >
                        {label}
                      </label>
                      {description && (
                        <p id={descId} className="text-xs text-muted-foreground">
                          {description}
                        </p>
                      )}
                    </div>
                    <Switch
                      id={switchId}
                      checked={item.email_enabled}
                      disabled={isPending}
                      aria-describedby={description ? descId : undefined}
                      onCheckedChange={(checked) => {
                        void handleToggle(item.notification_type, checked);
                      }}
                    />
                  </li>
                );
              })}
            </ul>
          </>
        ) : null}
      </CardContent>
    </Card>
  );
}
