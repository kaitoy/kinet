import * as DialogPrimitive from '@radix-ui/react-dialog';
import { X } from 'lucide-react';
import type { ComponentProps } from 'react';
import { useReturnFocus } from '@/lib/useReturnFocus';
import { cn } from '@/lib/utils';

/** Props for {@link Dialog}. */
export type DialogProps = ComponentProps<typeof DialogPrimitive.Root>;

/**
 * Accessible modal dialog root built on Radix UI.
 */
export function Dialog({ ...props }: DialogProps) {
  return <DialogPrimitive.Root data-slot="dialog" {...props} />;
}

/** Props for {@link DialogTrigger}. */
export type DialogTriggerProps = ComponentProps<typeof DialogPrimitive.Trigger>;

/**
 * Interactive control that opens its parent {@link Dialog}.
 */
export function DialogTrigger({ ...props }: DialogTriggerProps) {
  return <DialogPrimitive.Trigger data-slot="dialog-trigger" {...props} />;
}

/** Props for {@link DialogPortal}. */
export type DialogPortalProps = ComponentProps<typeof DialogPrimitive.Portal>;

/**
 * Portals dialog overlay and content under `document.body`.
 */
export function DialogPortal({ ...props }: DialogPortalProps) {
  return <DialogPrimitive.Portal data-slot="dialog-portal" {...props} />;
}

/** Props for {@link DialogClose}. */
export type DialogCloseProps = ComponentProps<typeof DialogPrimitive.Close>;

/**
 * Button primitive that closes the enclosing {@link Dialog}.
 */
export function DialogClose({ ...props }: DialogCloseProps) {
  return <DialogPrimitive.Close data-slot="dialog-close" {...props} />;
}

/** Props for {@link DialogOverlay}. */
export type DialogOverlayProps = ComponentProps<typeof DialogPrimitive.Overlay>;

/**
 * Full-viewport `z-50` scrim backdrop using `--color-scrim` (opaque tint, zero blur).
 */
export function DialogOverlay({ className, ...props }: DialogOverlayProps) {
  return (
    <DialogPrimitive.Overlay
      data-slot="dialog-overlay"
      className={cn(
        'fixed inset-0 z-50 bg-[var(--color-scrim)] duration-150 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link DialogContent}. */
export interface DialogContentProps extends ComponentProps<typeof DialogPrimitive.Content> {
  /** Whether to display the default top-right close button (`true` by default). */
  showCloseButton?: boolean;
}

/** Dialog surface inside the portal, so that it mounts each time the dialog opens. */
function DialogSurface({
  className,
  children,
  showCloseButton = true,
  onCloseAutoFocus,
  ...props
}: DialogContentProps) {
  return (
    <DialogPrimitive.Content
      onCloseAutoFocus={useReturnFocus(onCloseAutoFocus)}
      data-slot="dialog-content"
      className={cn(
        'fixed top-[50%] left-[50%] z-50 grid w-full max-w-[calc(100%-2rem)] translate-x-[-50%] translate-y-[-50%] gap-4 rounded-[var(--radius-panel)] border border-border bg-card p-6 text-card-foreground shadow-[var(--surfaces-shadow-dialog)] duration-150 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 sm:max-w-lg',
        className,
      )}
      {...props}
    >
      {children}
      {showCloseButton && (
        <DialogPrimitive.Close
          data-slot="dialog-close"
          aria-label="Close"
          className="absolute top-4 end-4 inline-flex size-7 cursor-pointer items-center justify-center rounded-[var(--radius-xs)] text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:pointer-events-none [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4"
        >
          <X className="size-4" aria-hidden="true" />
        </DialogPrimitive.Close>
      )}
    </DialogPrimitive.Content>
  );
}

/**
 * Portaled, centered `z-50` modal dialog surface with opaque card background,
 * `--surfaces-shadow-dialog` elevation, and optional built-in close button. Closing it returns the
 * focus to the element that had it before.
 */
export function DialogContent(props: DialogContentProps) {
  return (
    <DialogPortal>
      <DialogOverlay />
      <DialogSurface {...props} />
    </DialogPortal>
  );
}

/** Props for {@link DialogHeader}. */
export type DialogHeaderProps = ComponentProps<'div'>;

/**
 * Vertical title and description stack at the top of {@link DialogContent}.
 */
export function DialogHeader({ className, ...props }: DialogHeaderProps) {
  return (
    <div
      data-slot="dialog-header"
      className={cn('flex flex-col gap-2 text-center sm:text-start', className)}
      {...props}
    />
  );
}

/** Props for {@link DialogFooter}. */
export type DialogFooterProps = ComponentProps<'div'>;

/**
 * Responsive action bar positioned at the bottom of {@link DialogContent}.
 */
export function DialogFooter({ className, ...props }: DialogFooterProps) {
  return (
    <div
      data-slot="dialog-footer"
      className={cn('flex flex-col-reverse gap-2 sm:flex-row sm:justify-end', className)}
      {...props}
    />
  );
}

/** Props for {@link DialogTitle}. */
export type DialogTitleProps = ComponentProps<typeof DialogPrimitive.Title>;

/**
 * Accessible dialog heading wired automatically via `aria-labelledby`.
 */
export function DialogTitle({ className, ...props }: DialogTitleProps) {
  return (
    <DialogPrimitive.Title
      data-slot="dialog-title"
      className={cn('text-lg leading-none font-semibold tracking-tight', className)}
      {...props}
    />
  );
}

/** Props for {@link DialogDescription}. */
export type DialogDescriptionProps = ComponentProps<typeof DialogPrimitive.Description>;

/**
 * Supporting explanatory text wired automatically via `aria-describedby`.
 */
export function DialogDescription({ className, ...props }: DialogDescriptionProps) {
  return (
    <DialogPrimitive.Description
      data-slot="dialog-description"
      className={cn('text-sm text-muted-foreground', className)}
      {...props}
    />
  );
}
