import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Input}. */
export type InputProps = ComponentProps<'input'>;

/**
 * Single-line text input styled with workspace control height, semantic borders,
 * and accessible `:focus-visible` ring styling.
 */
export function Input({ className, type, ...props }: InputProps) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        'flex h-[var(--control-height)] w-full min-w-0 rounded-[var(--radius-control)] border border-input bg-card px-3 py-1 text-sm text-foreground transition-colors file:inline-flex file:h-7 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground placeholder:text-muted-foreground selection:bg-primary selection:text-primary-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:border-ring aria-invalid:border-destructive aria-invalid:ring-destructive/25 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50',
        className,
      )}
      {...props}
    />
  );
}
