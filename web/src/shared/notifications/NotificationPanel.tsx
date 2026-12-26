import { Check } from 'lucide-react';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type JSX,
  type RefObject,
} from 'react';
import { createPortal } from 'react-dom';
import { Button } from '@/components/ui/button';
import type { NotificationRecord } from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { useNotifications } from './NotificationsContext';
import { formatNotificationRelativeTime } from './format';

/** Props for {@link NotificationPanel}. */
export interface NotificationPanelProps {
  /** Whether the dropdown panel is currently visible. */
  open: boolean;
  /** Stable DOM `id` linking the panel to the trigger button's `aria-controls`. */
  panelId: string;
  /** Reference to the trigger button used for viewport-clamped positioning and focus return. */
  anchorRef: RefObject<HTMLElement | null>;
  /** Called when the panel should close (Escape, outside click, selection, or View all). */
  onClose: () => void;
  /** Called when the user selects an unread notification to open its referenced ticket. */
  onOpenTicket: (notification: NotificationRecord) => void;
  /** Called when the user clicks "View all notifications" in the panel footer. */
  onOpenHistory: () => void;
}

interface PanelPosition {
  top: number;
  left: number;
  width: number;
}

const MAX_PANEL_WIDTH = 360;
const VIEWPORT_PADDING = 8;
const ANCHOR_GAP = 8;

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function computePanelPosition(anchor: HTMLElement | null): PanelPosition {
  const viewportWidth = typeof window !== 'undefined' ? window.innerWidth : 1024;
  const width = Math.min(MAX_PANEL_WIDTH, Math.max(0, viewportWidth - VIEWPORT_PADDING * 2));
  if (!anchor) {
    return { top: VIEWPORT_PADDING, left: VIEWPORT_PADDING, width };
  }
  const rect = anchor.getBoundingClientRect();
  const preferredLeft = rect.right - width;
  const maxLeft = Math.max(VIEWPORT_PADDING, viewportWidth - width - VIEWPORT_PADDING);
  const left = Math.max(VIEWPORT_PADDING, Math.min(preferredLeft, maxLeft));
  const top = rect.bottom + ANCHOR_GAP;
  return { top, left, width };
}

/**
 * Portaled `z-50` unread notifications popover anchored beneath {@link NotificationBell}.
 *
 * Displays unread notifications newest-first with quick per-row and bulk mark-read actions,
 * keyboard focus management, and navigation to the full notification history screen.
 */
export function NotificationPanel({
  open,
  panelId,
  anchorRef,
  onClose,
  onOpenTicket,
  onOpenHistory,
}: NotificationPanelProps): JSX.Element | null {
  const { unreadItems, unreadCount, markRead, markAllRead } = useNotifications();
  const panelRef = useRef<HTMLDivElement | null>(null);
  const [position, setPosition] = useState<PanelPosition>({
    top: 0,
    left: VIEWPORT_PADDING,
    width: MAX_PANEL_WIDTH,
  });

  const updatePosition = useCallback(() => {
    setPosition(computePanelPosition(anchorRef.current));
  }, [anchorRef]);

  useLayoutEffect(() => {
    if (!open) {
      return;
    }
    updatePosition();
  }, [open, updatePosition]);

  useEffect(() => {
    if (!open) {
      return;
    }
    panelRef.current?.focus();

    window.addEventListener('scroll', updatePosition, true);
    window.addEventListener('resize', updatePosition);
    return () => {
      window.removeEventListener('scroll', updatePosition, true);
      window.removeEventListener('resize', updatePosition);
    };
  }, [open, updatePosition]);

  useEffect(() => {
    if (!open) {
      return;
    }
    const panel = panelRef.current;
    if (panel && !(document.activeElement instanceof Node && panel.contains(document.activeElement))) {
      panel.focus();
    }
  }, [open, unreadItems.length]);

  useEffect(() => {
    if (!open) {
      return;
    }

    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        onClose();
        anchorRef.current?.focus();
        return;
      }

      if (event.key !== 'Tab') {
        return;
      }

      const panel = panelRef.current;
      if (!panel) {
        return;
      }

      const focusable = panel.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR);
      if (focusable.length === 0) {
        event.preventDefault();
        panel.focus();
        return;
      }

      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      const active = document.activeElement;
      const insidePanel = active instanceof Node && panel.contains(active);
      if (event.shiftKey) {
        if (!insidePanel || active === first || active === panel) {
          event.preventDefault();
          last.focus();
        }
      } else if (!insidePanel || active === last || active === panel) {
        event.preventDefault();
        first.focus();
      }
    }

    function handleOutsidePointer(event: PointerEvent | MouseEvent) {
      const target = event.target as Node | null;
      if (!target) {
        return;
      }
      if (panelRef.current?.contains(target) || anchorRef.current?.contains(target)) {
        return;
      }
      onClose();
    }

    window.addEventListener('keydown', handleKeyDown);
    window.addEventListener('pointerdown', handleOutsidePointer);
    window.addEventListener('mousedown', handleOutsidePointer);
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
      window.removeEventListener('pointerdown', handleOutsidePointer);
      window.removeEventListener('mousedown', handleOutsidePointer);
    };
  }, [open, onClose, anchorRef]);

  if (!open || typeof document === 'undefined') {
    return null;
  }

  return createPortal(
    <div
      id={panelId}
      ref={panelRef}
      role="dialog"
      aria-label="Notifications"
      tabIndex={-1}
      data-testid="notification-panel"
      data-kinet-popover="true"
      style={{
        top: `${position.top}px`,
        left: `${position.left}px`,
        width: `${position.width}px`,
      }}
      className="fixed z-50 flex flex-col overflow-hidden rounded-[var(--radius-panel)] border border-border bg-popover text-popover-foreground shadow-[var(--surfaces-shadow-dialog)] focus:outline-none"
    >
      <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border px-3.5 py-2.5">
        <h2 className="text-sm font-semibold text-popover-foreground">Notifications</h2>
        {unreadCount > 0 && (
          <Button
            type="button"
            variant="ghost"
            size="compact"
            data-testid="notification-mark-all-read"
            className="h-7 px-2 text-xs font-medium text-primary hover:text-primary"
            onClick={() => void markAllRead()}
          >
            Mark all read
          </Button>
        )}
      </div>

      <div className="max-h-[60dvh] overflow-y-auto overscroll-contain">
        {unreadItems.length === 0 ? (
          <p className="px-4 py-8 text-center text-xs text-muted-foreground">
            No unread notifications
          </p>
        ) : (
          <ul className="divide-y divide-border/60">
            {unreadItems.map((notification) => (
              <li
                key={notification.id}
                data-testid="notification-item"
                className="flex items-start gap-2 px-3 py-2.5 transition-colors hover:bg-muted/60"
              >
                <button
                  type="button"
                  onClick={() => {
                    void markRead(notification.id);
                    onClose();
                    onOpenTicket(notification);
                  }}
                  className="flex min-w-0 flex-1 cursor-pointer items-start gap-2.5 rounded-[var(--radius-xs)] text-start focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring"
                >
                  <span
                    aria-hidden="true"
                    className="mt-1.5 size-2 shrink-0 rounded-full bg-primary"
                  />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="block truncate text-xs font-semibold text-popover-foreground">
                      {notification.title}
                    </span>
                    {notification.body && (
                      <span className="line-clamp-2 text-xs text-muted-foreground">
                        {notification.body}
                      </span>
                    )}
                    <time
                      dateTime={notification.created_at}
                      title={formatTimestamp(notification.created_at)}
                      className="mt-0.5 block font-mono text-[0.6875rem] text-muted-foreground tabular-nums"
                    >
                      {formatNotificationRelativeTime(notification.created_at)}
                    </time>
                  </span>
                </button>

                <Button
                  type="button"
                  variant="ghost"
                  size="compact"
                  aria-label="Mark as read"
                  title="Mark as read"
                  data-testid="notification-mark-read"
                  className="size-7 shrink-0 p-0 text-muted-foreground hover:text-foreground"
                  onClick={() => void markRead(notification.id)}
                >
                  <Check className="size-3.5" aria-hidden="true" focusable="false" />
                </Button>
              </li>
            ))}
          </ul>
        )}
      </div>

      <div className="shrink-0 border-t border-border p-1.5">
        <Button
          type="button"
          variant="ghost"
          size="compact"
          data-testid="notification-view-all"
          className="w-full justify-center text-xs font-semibold text-primary hover:text-primary"
          onClick={() => {
            onClose();
            onOpenHistory();
          }}
        >
          View all notifications
        </Button>
      </div>
    </div>,
    document.body,
  );
}
