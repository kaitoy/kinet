import { cn } from '@/lib/utils';

/** Props for {@link Progress}. */
export interface ProgressProps {
  /** Progress percentage in the range `0..100` (values outside this range are clamped). */
  value: number;
  /** Optional CSS classes merged onto the progressbar track element. */
  className?: string;
  /** Accessible label describing the operation being measured. */
  'aria-label'?: string;
}

/**
 * Accessible linear progress bar rendered with semantic Tailwind tokens instead of a native
 * `<progress>` element.
 */
export function Progress({ value, className, 'aria-label': ariaLabel }: ProgressProps) {
  const clamped = Number.isFinite(value) ? Math.min(100, Math.max(0, value)) : 0;

  return (
    <div
      data-slot="progress"
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={clamped}
      aria-label={ariaLabel}
      className={cn('relative h-1.5 w-full overflow-hidden rounded-full bg-muted', className)}
    >
      <div
        data-slot="progress-indicator"
        className="h-full bg-primary transition-[width] duration-[var(--motion-duration-fast)] ease-out"
        style={{ width: `${clamped}%` }}
      />
    </div>
  );
}
