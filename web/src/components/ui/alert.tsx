import { cva, type VariantProps } from 'class-variance-authority';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/**
 * Style variants for {@link Alert}, mapping `default` and `destructive` states to
 * workspace-aware OKLCH card and critical tokens.
 */
export const alertVariants = cva(
  'relative grid w-full grid-cols-[0_1fr] items-start gap-y-0.5 rounded-[var(--radius-control)] border px-4 py-3 text-sm has-[>svg]:grid-cols-[calc(var(--spacing)*4)_1fr] has-[>svg]:gap-x-3 [&>svg]:size-4 [&>svg]:translate-y-0.5 [&>svg]:text-current',
  {
    variants: {
      variant: {
        default: 'border-border bg-card text-card-foreground',
        destructive:
          'border-[var(--color-critical-border)] border-s-[3px] border-s-destructive bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)] [&>svg]:text-[var(--color-critical-fg)] *:data-[slot=alert-description]:text-[var(--color-critical-fg)]',
      },
    },
    defaultVariants: {
      variant: 'default',
    },
  },
);

/** Props for {@link Alert}. */
export type AlertProps = ComponentProps<'div'> & VariantProps<typeof alertVariants>;

/**
 * Inline notification banner defaulting to `role="alert"` (overridable to `role="status"`
 * for polite announcements).
 */
export function Alert({ className, variant, ...props }: AlertProps) {
  return (
    <div
      data-slot="alert"
      role="alert"
      className={cn(alertVariants({ variant }), className)}
      {...props}
    />
  );
}

/** Props for {@link AlertTitle}. */
export type AlertTitleProps = ComponentProps<'div'>;

/**
 * Concise heading line rendered inside {@link Alert}.
 */
export function AlertTitle({ className, ...props }: AlertTitleProps) {
  return (
    <div
      data-slot="alert-title"
      className={cn('col-start-2 line-clamp-1 min-h-4 font-semibold tracking-tight', className)}
      {...props}
    />
  );
}

/** Props for {@link AlertDescription}. */
export type AlertDescriptionProps = ComponentProps<'div'>;

/**
 * Detailed message body rendered inside {@link Alert}.
 */
export function AlertDescription({ className, ...props }: AlertDescriptionProps) {
  return (
    <div
      data-slot="alert-description"
      className={cn(
        'col-start-2 grid justify-items-start gap-1 text-sm text-muted-foreground [&_p]:leading-relaxed',
        className,
      )}
      {...props}
    />
  );
}
