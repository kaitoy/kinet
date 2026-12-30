import { AlertTriangle } from 'lucide-react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import type { KinetPowerSyncConnector, SyncRejectEvent } from '../sync/connector';

/** Props for {@link ConflictToast}. */
export interface ConflictToastProps {
  /** PowerSync connector emitting upload conflict / rejection events. */
  connector?: KinetPowerSyncConnector;
  /** Optional pre-populated sync rejection events (primarily for tests). */
  initialEvents?: SyncRejectEvent[];
  /** Hides the notification tray while a modal overlay (`Dialog`/`CommandDialog`) is active. */
  suppressed?: boolean;
}

interface ToastItem {
  id: string;
  event: SyncRejectEvent;
}

function formatConflictValue(value: unknown): string {
  if (value === null || value === undefined) {
    return 'null';
  }
  if (typeof value === 'string') {
    return value;
  }
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

/**
 * Persistent bottom-right sync notification tray (`z-40`, strictly below `z-50` Radix overlays)
 * surfacing `409` field conflicts and rejected optimistic writes until explicitly dismissed.
 */
export function ConflictToast({
  connector,
  initialEvents = [],
  suppressed = false,
}: ConflictToastProps) {
  const [items, setItems] = useState<ToastItem[]>(() =>
    initialEvents.map((event, idx) => ({
      id: `init-${idx}-${event.transactionId ?? idx}`,
      event,
    })),
  );
  const regionRef = useRef<HTMLDivElement | null>(null);
  const nextIdRef = useRef(0);
  const previousFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!connector) {
      return;
    }
    return connector.onSyncError((event) => {
      nextIdRef.current += 1;
      const id = `sync-err-${nextIdRef.current}-${event.transactionId ?? 'tx'}`;
      setItems((prev) => [...prev, { id, event }]);
    });
  }, [connector]);

  const visibleItems = suppressed ? [] : items;

  const dismissItem = useCallback(
    (id: string, targetElement: HTMLElement | null) => {
      const remaining = items.filter((item) => item.id !== id);
      setItems(remaining);

      if (remaining.length === 0) {
        if (previousFocusRef.current && document.contains(previousFocusRef.current)) {
          previousFocusRef.current.focus();
        }
        return;
      }

      const container = regionRef.current;
      if (container && targetElement && container.contains(targetElement)) {
        requestAnimationFrame(() => {
          const nextDismissButton = container.querySelector<HTMLButtonElement>(
            'button[data-toast-dismiss="true"]',
          );
          nextDismissButton?.focus();
        });
      }
    },
    [items],
  );

  return (
    <div
      ref={regionRef}
      role="region"
      aria-label="Sync notifications"
      aria-live="assertive"
      hidden={visibleItems.length === 0}
      className={cn(
        'fixed right-4 bottom-4 z-40 w-[min(92vw,28rem)] flex-col gap-3',
        visibleItems.length === 0 ? 'hidden' : 'flex',
      )}
      onFocus={(event) => {
        if (
          event.relatedTarget instanceof HTMLElement &&
          !regionRef.current?.contains(event.relatedTarget)
        ) {
          previousFocusRef.current = event.relatedTarget;
        }
      }}
    >
      {visibleItems.map(({ id, event }) => {
        // A 409 without fields is a broken business rule, such as a missing approval.
        const isConflict = event.status === 409 && Boolean(event.conflicts?.length);
        return (
          <article
            key={id}
            className="flex flex-col gap-2 rounded-[var(--radius-panel)] border border-[var(--color-critical-border)] border-s-4 border-s-[var(--color-critical-border)] bg-card p-3.5 text-card-foreground shadow-[var(--surfaces-shadow-toast)]"
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <AlertTriangle
                  className="size-4 shrink-0 text-[var(--color-critical-fg)]"
                  aria-hidden="true"
                  focusable="false"
                />
                <strong className="text-sm font-semibold text-foreground">
                  {isConflict ? 'Sync Conflict (409)' : `Sync Rejected (${event.status})`}
                </strong>
              </div>
              <Button
                type="button"
                variant="outline"
                size="compact"
                data-toast-dismiss="true"
                aria-label="Dismiss notification"
                onClick={(e) => dismissItem(id, e.currentTarget)}
              >
                Dismiss
              </Button>
            </div>
            <p className="text-sm text-[var(--color-critical-fg)]">{event.message}</p>
            {event.conflicts && event.conflicts.length > 0 && (
              <ul className="flex flex-col gap-1 text-[0.8125rem]">
                {event.conflicts.map((conflict, idx) => (
                  <li key={`${conflict.field}-${idx}`} className="font-mono text-xs leading-relaxed">
                    <code className="rounded-[var(--radius-xs)] bg-muted px-1 py-0.5 text-foreground">
                      {conflict.field}
                    </code>{' '}
                    — Server value:{' '}
                    <strong className="font-semibold text-foreground">
                      {formatConflictValue(conflict.server_value)}
                    </strong>{' '}
                    <span className="text-muted-foreground">
                      (Your edit: {formatConflictValue(conflict.client_value)})
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </article>
        );
      })}
    </div>
  );
}
