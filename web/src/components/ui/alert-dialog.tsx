import * as AlertDialogPrimitive from '@radix-ui/react-alert-dialog';
import type { ComponentProps } from 'react';
import { buttonVariants } from '@/components/ui/button';
import { useReturnFocus } from '@/lib/useReturnFocus';
import { cn } from '@/lib/utils';

/** Props for {@link AlertDialog}. */
export type AlertDialogProps = ComponentProps<typeof AlertDialogPrimitive.Root>;

/**
 * Accessible confirmation modal root interrupting the user for high-impact actions.
 */
export function AlertDialog({ ...props }: AlertDialogProps) {
  return <AlertDialogPrimitive.Root data-slot="alert-dialog" {...props} />;
}

/** Props for {@link AlertDialogTrigger}. */
export type AlertDialogTriggerProps = ComponentProps<typeof AlertDialogPrimitive.Trigger>;

/**
 * Control opening its enclosing {@link AlertDialog}.
 */
export function AlertDialogTrigger({ ...props }: AlertDialogTriggerProps) {
  return <AlertDialogPrimitive.Trigger data-slot="alert-dialog-trigger" {...props} />;
}

/** Props for {@link AlertDialogPortal}. */
export type AlertDialogPortalProps = ComponentProps<typeof AlertDialogPrimitive.Portal>;

/**
 * Portals alert dialog overlay and content under `document.body`.
 */
export function AlertDialogPortal({ ...props }: AlertDialogPortalProps) {
  return <AlertDialogPrimitive.Portal data-slot="alert-dialog-portal" {...props} />;
}

/** Props for {@link AlertDialogOverlay}. */
export type AlertDialogOverlayProps = ComponentProps<typeof AlertDialogPrimitive.Overlay>;

/**
 * Full-viewport `z-50` scrim backdrop using `--color-scrim` (opaque tint, zero blur).
 */
export function AlertDialogOverlay({ className, ...props }: AlertDialogOverlayProps) {
  return (
    <AlertDialogPrimitive.Overlay
      data-slot="alert-dialog-overlay"
      className={cn(
        'fixed inset-0 z-50 bg-[var(--color-scrim)] duration-150 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link AlertDialogContent}. */
export type AlertDialogContentProps = ComponentProps<typeof AlertDialogPrimitive.Content>;

/** Alert dialog panel inside the portal, so that it mounts each time the dialog opens. */
function AlertDialogSurface({ className, onCloseAutoFocus, ...props }: AlertDialogContentProps) {
  return (
    <AlertDialogPrimitive.Content
      onCloseAutoFocus={useReturnFocus(onCloseAutoFocus)}
      data-slot="alert-dialog-content"
      className={cn(
        'fixed top-[50%] left-[50%] z-50 grid w-full max-w-[calc(100%-2rem)] translate-x-[-50%] translate-y-[-50%] gap-4 rounded-[var(--radius-panel)] border border-border bg-card p-6 text-card-foreground shadow-[var(--surfaces-shadow-dialog)] duration-150 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0 data-[state=closed]:zoom-out-95 data-[state=open]:zoom-in-95 sm:max-w-lg',
        className,
      )}
      {...props}
    />
  );
}

/**
 * Portaled `z-50` alert dialog panel rendered with opaque card surface tokens. Closing it returns
 * the focus to the element that had it before.
 */
export function AlertDialogContent(props: AlertDialogContentProps) {
  return (
    <AlertDialogPortal>
      <AlertDialogOverlay />
      <AlertDialogSurface {...props} />
    </AlertDialogPortal>
  );
}

/** Props for {@link AlertDialogHeader}. */
export type AlertDialogHeaderProps = ComponentProps<'div'>;

/**
 * Title and description container inside {@link AlertDialogContent}.
 */
export function AlertDialogHeader({ className, ...props }: AlertDialogHeaderProps) {
  return (
    <div
      data-slot="alert-dialog-header"
      className={cn('flex flex-col gap-2 text-center sm:text-start', className)}
      {...props}
    />
  );
}

/** Props for {@link AlertDialogFooter}. */
export type AlertDialogFooterProps = ComponentProps<'div'>;

/**
 * Action button row positioned at the bottom of {@link AlertDialogContent}.
 */
export function AlertDialogFooter({ className, ...props }: AlertDialogFooterProps) {
  return (
    <div
      data-slot="alert-dialog-footer"
      className={cn('flex flex-col-reverse gap-2 sm:flex-row sm:justify-end', className)}
      {...props}
    />
  );
}

/** Props for {@link AlertDialogTitle}. */
export type AlertDialogTitleProps = ComponentProps<typeof AlertDialogPrimitive.Title>;

/**
 * Accessible heading labeling {@link AlertDialogContent}.
 */
export function AlertDialogTitle({ className, ...props }: AlertDialogTitleProps) {
  return (
    <AlertDialogPrimitive.Title
      data-slot="alert-dialog-title"
      className={cn('text-lg font-semibold tracking-tight', className)}
      {...props}
    />
  );
}

/** Props for {@link AlertDialogDescription}. */
export type AlertDialogDescriptionProps = ComponentProps<typeof AlertDialogPrimitive.Description>;

/**
 * Accessible description detailing the consequences of confirming {@link AlertDialog}.
 */
export function AlertDialogDescription({ className, ...props }: AlertDialogDescriptionProps) {
  return (
    <AlertDialogPrimitive.Description
      data-slot="alert-dialog-description"
      className={cn('text-sm text-muted-foreground', className)}
      {...props}
    />
  );
}

/** Props for {@link AlertDialogAction}. */
export type AlertDialogActionProps = ComponentProps<typeof AlertDialogPrimitive.Action>;

/**
 * Confirmation action button styled with {@link buttonVariants} defaults.
 */
export function AlertDialogAction({ className, ...props }: AlertDialogActionProps) {
  return (
    <AlertDialogPrimitive.Action
      data-slot="alert-dialog-action"
      className={cn(buttonVariants(), className)}
      {...props}
    />
  );
}

/** Props for {@link AlertDialogCancel}. */
export type AlertDialogCancelProps = ComponentProps<typeof AlertDialogPrimitive.Cancel>;

/**
 * Safe dismissal button styled with outline {@link buttonVariants}.
 */
export function AlertDialogCancel({ className, ...props }: AlertDialogCancelProps) {
  return (
    <AlertDialogPrimitive.Cancel
      data-slot="alert-dialog-cancel"
      className={cn(buttonVariants({ variant: 'outline' }), className)}
      {...props}
    />
  );
}
