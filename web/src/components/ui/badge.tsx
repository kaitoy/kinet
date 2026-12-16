import { Slot } from '@radix-ui/react-slot';
import { cva, type VariantProps } from 'class-variance-authority';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/**
 * Style variants for {@link Badge}, supporting semantic defaults and custom domain badge overrides.
 */
export const badgeVariants = cva(
  'inline-flex w-fit shrink-0 items-center justify-center gap-1 whitespace-nowrap rounded-[var(--radius-full)] border px-2 py-0.5 text-xs font-semibold transition-colors [&>svg]:pointer-events-none [&>svg]:size-3 focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background',
  {
    variants: {
      variant: {
        default:
          'border-transparent bg-primary text-primary-foreground [a&]:hover:bg-[var(--color-accent-hover)]',
        secondary:
          'border-border bg-secondary text-secondary-foreground [a&]:hover:bg-[var(--color-surface-recessed)]',
        destructive:
          'border-transparent bg-destructive text-destructive-foreground [a&]:hover:bg-[var(--color-danger-hover)]',
        outline: 'border-border bg-card text-foreground [a&]:hover:bg-muted',
      },
    },
    defaultVariants: {
      variant: 'default',
    },
  },
);

/** Props for {@link Badge}. */
export interface BadgeProps
  extends ComponentProps<'span'>,
    VariantProps<typeof badgeVariants> {
  /** Renders the child element directly via Radix `Slot` instead of `<span>`. */
  asChild?: boolean;
}

/**
 * Compact pill badge for counts, statuses, roles, and metadata labels.
 */
export function Badge({ className, variant, asChild = false, ...props }: BadgeProps) {
  const Comp = asChild ? Slot : 'span';

  return (
    <Comp data-slot="badge" className={cn(badgeVariants({ variant }), className)} {...props} />
  );
}
