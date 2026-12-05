import { useCallback, useEffect, useRef, useState } from 'react';
import type { KinetPowerSyncConnector, SyncRejectEvent } from '../sync/connector';

export interface ConflictToastProps {
  connector?: KinetPowerSyncConnector;
  initialEvents?: SyncRejectEvent[];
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

  useEffect(() => {
    const el = regionRef.current;
    if (!el || typeof el.showPopover !== 'function' || typeof el.hidePopover !== 'function') {
      return;
    }
    try {
      if (visibleItems.length > 0) {
        if (!el.matches(':popover-open')) {
          el.showPopover();
        }
      } else if (el.matches(':popover-open')) {
        el.hidePopover();
      }
    } catch {
      // Ignore popover API errors in environments with partial support.
    }
  }, [visibleItems.length]);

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
      popover="manual"
      hidden={visibleItems.length === 0}
      className="ops-toast-region"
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
        const isConflict = event.status === 409;
        return (
          <article
            key={id}
            className={`ops-toast${isConflict ? ' ops-toast-conflict' : ' ops-toast-error'}`}
          >
            <div className="ops-toast-header">
              <strong>
                {isConflict
                  ? 'Sync Conflict (409)'
                  : `Sync Rejected (${event.status})`}
              </strong>
              <button
                type="button"
                data-toast-dismiss="true"
                className="btn btn-secondary ops-btn-compact"
                aria-label="Dismiss notification"
                onClick={(e) => dismissItem(id, e.currentTarget)}
              >
                Dismiss
              </button>
            </div>
            <p className="ops-toast-message">{event.message}</p>
            {event.conflicts && event.conflicts.length > 0 && (
              <ul className="ops-conflict-list">
                {event.conflicts.map((conflict, idx) => (
                  <li key={`${conflict.field}-${idx}`}>
                    <code>{conflict.field}</code> — Server value:{' '}
                    <strong>{formatConflictValue(conflict.server_value)}</strong>{' '}
                    <span className="ops-muted">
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
