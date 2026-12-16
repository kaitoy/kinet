import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

/** Props for {@link Skeleton}. */
export type SkeletonProps = ComponentProps<'div'>;

/**
 * Network-loading placeholder block using `bg-muted` and reduced-motion-safe pulse styling.
 */
export function Skeleton({ className, ...props }: SkeletonProps) {
  return (
    <div
      data-slot="skeleton"
      className={cn('animate-pulse rounded-[var(--radius-control)] bg-muted', className)}
      {...props}
    />
  );
}
