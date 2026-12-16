import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Textarea}. */
export type TextareaProps = ComponentProps<'textarea'>;

/**
 * Multi-line text input styled with opaque card surface tokens, vertical resizing,
 * and accessible `:focus-visible` ring styling.
 */
export function Textarea({ className, ...props }: TextareaProps) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(
        'flex min-h-20 w-full resize-y rounded-[var(--radius-control)] border border-input bg-card px-3 py-2 text-sm text-foreground transition-colors placeholder:text-muted-foreground selection:bg-primary selection:text-primary-foreground focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:border-ring aria-invalid:border-destructive aria-invalid:ring-destructive/25 disabled:cursor-not-allowed disabled:opacity-50',
        className,
      )}
      {...props}
    />
  );
}
