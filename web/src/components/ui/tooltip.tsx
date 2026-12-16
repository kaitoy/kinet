import * as TooltipPrimitive from '@radix-ui/react-tooltip';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link TooltipProvider}. */
export type TooltipProviderProps = ComponentProps<typeof TooltipPrimitive.Provider>;

/**
 * Coordinates hover/focus tooltip timing across descendant {@link Tooltip} instances.
 */
export function TooltipProvider({ delayDuration = 200, ...props }: TooltipProviderProps) {
  return (
    <TooltipPrimitive.Provider
      data-slot="tooltip-provider"
      delayDuration={delayDuration}
      {...props}
    />
  );
}

/** Props for {@link Tooltip}. */
export type TooltipProps = ComponentProps<typeof TooltipPrimitive.Root>;

/**
 * Accessible hover and keyboard-focus hint root built on Radix UI.
 */
export function Tooltip({ ...props }: TooltipProps) {
  return <TooltipPrimitive.Root data-slot="tooltip" {...props} />;
}

/** Props for {@link TooltipTrigger}. */
export type TooltipTriggerProps = ComponentProps<typeof TooltipPrimitive.Trigger>;

/**
 * Target element that reveals {@link TooltipContent} on hover or focus.
 */
export function TooltipTrigger({ ...props }: TooltipTriggerProps) {
  return <TooltipPrimitive.Trigger data-slot="tooltip-trigger" {...props} />;
}

/** Props for {@link TooltipContent}. */
export type TooltipContentProps = ComponentProps<typeof TooltipPrimitive.Content>;

/**
 * Portaled, opaque `z-50` tooltip surface using `--popover` tokens and subtle 150ms motion.
 */
export function TooltipContent({
  className,
  sideOffset = 6,
  children,
  ...props
}: TooltipContentProps) {
  return (
    <TooltipPrimitive.Portal>
      <TooltipPrimitive.Content
        data-slot="tooltip-content"
        sideOffset={sideOffset}
        className={cn(
          'z-50 w-fit max-w-xs origin-[var(--radix-tooltip-content-transform-origin)] rounded-[var(--radius-xs)] border border-border bg-popover px-2.5 py-1.5 text-xs text-balance text-popover-foreground shadow-[var(--surfaces-shadow-toast)] duration-150 animate-in fade-in-0 zoom-in-95 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2',
          className,
        )}
        {...props}
      >
        {children}
        <TooltipPrimitive.Arrow className="fill-popover" />
      </TooltipPrimitive.Content>
    </TooltipPrimitive.Portal>
  );
}
