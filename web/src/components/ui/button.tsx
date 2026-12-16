import { Slot } from '@radix-ui/react-slot';
import { cva, type VariantProps } from 'class-variance-authority';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/**
 * Style variants for {@link Button}, driven by workspace-aware control tokens
 * (`--control-height`, `--radius-control`, `--focus-ring-width`).
 */
export const buttonVariants = cva(
  'inline-flex items-center justify-center gap-2 whitespace-nowrap rounded-[var(--radius-control)] text-sm font-semibold cursor-pointer transition-colors duration-[var(--motion-duration-fast)] disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg:not([class*="size-"])]:size-4 shrink-0 [&_svg]:shrink-0 focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background aria-invalid:border-destructive aria-invalid:ring-destructive/25',
  {
    variants: {
      variant: {
        default: 'bg-primary text-primary-foreground hover:bg-[var(--color-accent-hover)] shadow-xs',
        secondary:
          'bg-secondary text-secondary-foreground border border-border hover:bg-[var(--color-surface-recessed)]',
        outline:
          'border border-[var(--color-border-strong)] bg-card text-foreground hover:bg-muted hover:text-foreground',
        ghost: 'bg-transparent text-foreground hover:bg-muted hover:text-foreground',
        destructive:
          'bg-destructive text-destructive-foreground hover:bg-[var(--color-danger-hover)] shadow-xs',
        link: 'bg-transparent text-primary underline-offset-4 hover:underline',
      },
      size: {
        default: 'h-[var(--control-height)] px-4 py-2 has-[>svg]:px-3',
        sm: 'h-8 rounded-[var(--radius-control)] gap-1.5 px-3 text-xs has-[>svg]:px-2.5',
        compact: 'h-8 rounded-[var(--radius-control)] gap-1.5 px-2.5 text-xs has-[>svg]:px-2',
        icon: 'size-[var(--control-height)] p-0',
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'default',
    },
  },
);

/** Props for {@link Button}. */
export interface ButtonProps
  extends ComponentProps<'button'>,
    VariantProps<typeof buttonVariants> {
  /** Renders the child element directly using Radix `Slot` instead of `<button>`. */
  asChild?: boolean;
}

/**
 * Workspace-adaptive action button supporting semantic variants, dense toolbar sizes,
 * and `asChild` composition.
 */
export function Button({ className, variant, size, asChild = false, ...props }: ButtonProps) {
  const Comp = asChild ? Slot : 'button';

  return (
    <Comp
      data-slot="button"
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}
