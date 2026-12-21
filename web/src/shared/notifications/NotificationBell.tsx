import { Bell } from 'lucide-react';
import { useCallback, useId, useRef, useState, type JSX } from 'react';
import { Button } from '@/components/ui/button';
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { NotificationRecord } from '@/shared/types';
import { NotificationPanel } from './NotificationPanel';
import { useNotifications } from './NotificationsContext';

/** Props for {@link NotificationBell}. */
export interface NotificationBellProps {
  /** Called when the user selects a notification to open its associated ticket. */
  onOpenTicket: (notification: NotificationRecord) => void;
  /** Called when the user clicks "View all notifications" in the dropdown panel. */
  onOpenHistory: () => void;
  /** Button height preset matching the surrounding header (`'sm'` in ops, `'default'` in portal). */
  buttonSize?: 'sm' | 'default';
}

/**
 * Header notification bell button with an unread count badge, accessible tooltip,
 * and anchored {@link NotificationPanel} popover.
 */
export function NotificationBell({
  onOpenTicket,
  onOpenHistory,
  buttonSize = 'default',
}: NotificationBellProps): JSX.Element {
  const { unreadCount } = useNotifications();
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const panelId = `kinet-notification-panel-${useId()}`;
  const [open, setOpen] = useState(false);
  const [tooltipOpen, setTooltipOpen] = useState(false);

  const label = unreadCount > 0 ? `Notifications (${unreadCount} unread)` : 'Notifications';
  const badgeText = unreadCount > 99 ? '99+' : String(unreadCount);

  const handleClose = useCallback(() => {
    setOpen(false);
  }, []);

  return (
    <TooltipProvider delayDuration={200}>
      <Tooltip
        open={!open && tooltipOpen}
        onOpenChange={(nextOpen) => setTooltipOpen(!open && nextOpen)}
      >
        <TooltipTrigger asChild>
          <Button
            ref={buttonRef}
            type="button"
            variant="outline"
            size={buttonSize}
            aria-label={label}
            aria-haspopup="dialog"
            aria-expanded={open}
            aria-controls={open ? panelId : undefined}
            data-testid="notification-bell"
            className={cn(
              'relative shrink-0 p-0 has-[>svg]:px-0',
              buttonSize === 'sm' ? 'w-8' : 'w-[var(--control-height)]',
            )}
            onClick={() => {
              setTooltipOpen(false);
              setOpen((prev) => !prev);
            }}
          >
            <Bell
              className={buttonSize === 'sm' ? 'size-3.5 shrink-0' : 'size-4 shrink-0'}
              aria-hidden="true"
              focusable="false"
            />
            {unreadCount > 0 && (
              <span
                data-testid="notification-bell-badge"
                aria-hidden="true"
                className="pointer-events-none absolute -top-1.5 -end-1.5 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 font-mono text-[0.625rem] leading-none font-bold text-primary-foreground tabular-nums shadow-xs"
              >
                {badgeText}
              </span>
            )}
          </Button>
        </TooltipTrigger>
        <TooltipContent>{label}</TooltipContent>
      </Tooltip>

      <NotificationPanel
        open={open}
        panelId={panelId}
        anchorRef={buttonRef}
        onClose={handleClose}
        onOpenTicket={onOpenTicket}
        onOpenHistory={onOpenHistory}
      />
    </TooltipProvider>
  );
}
