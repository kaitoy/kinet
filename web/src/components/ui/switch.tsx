import * as SwitchPrimitive from '@radix-ui/react-switch';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Switch}. */
export type SwitchProps = ComponentProps<typeof SwitchPrimitive.Root>;

/**
 * Accessible two-state toggle switch built on Radix UI with high-contrast light/dark
 * track and thumb tokens.
 */
export function Switch({ className, ...props }: SwitchProps) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        'peer inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors duration-[var(--motion-duration-fast)] focus-visible:outline-none focus-visible:ring-[length:var(--focus-ring-width)] focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background data-[state=checked]:bg-primary data-[state=unchecked]:border-[var(--color-border-strong)] data-[state=unchecked]:bg-[var(--color-surface-recessed)] disabled:cursor-not-allowed disabled:opacity-50',
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        className={cn(
          'pointer-events-none block size-3.5 rounded-full ring-0 transition-transform duration-[var(--motion-duration-fast)] data-[state=checked]:translate-x-4 data-[state=checked]:bg-primary-foreground data-[state=unchecked]:translate-x-0.5 data-[state=unchecked]:bg-[var(--color-ink-muted)]',
        )}
      />
    </SwitchPrimitive.Root>
  );
}
