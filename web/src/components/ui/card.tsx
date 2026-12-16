import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Card}. */
export type CardProps = ComponentProps<'div'>;

/**
 * Opaque panel container adapting border radius and elevation (`--shadow-panel`)
 * automatically to the active `ops` or `portal` workspace.
 */
export function Card({ className, ...props }: CardProps) {
  return (
    <div
      data-slot="card"
      className={cn(
        'flex flex-col gap-6 rounded-[var(--radius-panel)] border border-border bg-card py-6 text-card-foreground shadow-[var(--shadow-panel)]',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link CardHeader}. */
export type CardHeaderProps = ComponentProps<'div'>;

/**
 * Top header grid for {@link Card}, aligning title, description, and optional {@link CardAction}.
 */
export function CardHeader({ className, ...props }: CardHeaderProps) {
  return (
    <div
      data-slot="card-header"
      className={cn(
        '@container/card-header grid auto-rows-min grid-rows-[auto_auto] items-start gap-1.5 px-6 has-data-[slot=card-action]:grid-cols-[1fr_auto] [.border-b]:pb-6',
        className,
      )}
      {...props}
    />
  );
}

/** Props for {@link CardTitle}. */
export type CardTitleProps = ComponentProps<'div'>;

/**
 * Primary title text slot inside {@link CardHeader}.
 */
export function CardTitle({ className, ...props }: CardTitleProps) {
  return (
    <div
      data-slot="card-title"
      className={cn('leading-none font-semibold tracking-tight', className)}
      {...props}
    />
  );
}

/** Props for {@link CardDescription}. */
export type CardDescriptionProps = ComponentProps<'div'>;

/**
 * Supporting muted subtitle slot inside {@link CardHeader}.
 */
export function CardDescription({ className, ...props }: CardDescriptionProps) {
  return (
    <div
      data-slot="card-description"
      className={cn('text-sm text-muted-foreground', className)}
      {...props}
    />
  );
}

/** Props for {@link CardAction}. */
export type CardActionProps = ComponentProps<'div'>;

/**
 * Right-aligned action slot positioned alongside title and description in {@link CardHeader}.
 */
export function CardAction({ className, ...props }: CardActionProps) {
  return (
    <div
      data-slot="card-action"
      className={cn('col-start-2 row-span-2 row-start-1 self-start justify-self-end', className)}
      {...props}
    />
  );
}

/** Props for {@link CardContent}. */
export type CardContentProps = ComponentProps<'div'>;

/**
 * Main padded body container inside {@link Card}.
 */
export function CardContent({ className, ...props }: CardContentProps) {
  return <div data-slot="card-content" className={cn('px-6', className)} {...props} />;
}

/** Props for {@link CardFooter}. */
export type CardFooterProps = ComponentProps<'div'>;

/**
 * Bottom action or metadata row inside {@link Card}.
 */
export function CardFooter({ className, ...props }: CardFooterProps) {
  return (
    <div
      data-slot="card-footer"
      className={cn('flex items-center px-6 [.border-t]:pt-6', className)}
      {...props}
    />
  );
}
