/** Semantic tone of a status surface such as a badge, banner, or alert. */
export type Tone = 'accent' | 'critical' | 'high' | 'info' | 'resolved' | 'waiting';

/** Border, background, and text classes of each {@link Tone}, from the workspace tokens. */
export const TONE_CLASSES: Record<Tone, string> = {
  accent:
    'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
  critical:
    'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
  high:
    'border-[var(--color-high-border)] bg-[var(--color-high-bg)] text-[var(--color-high-fg)]',
  info:
    'border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)]',
  resolved:
    'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
  waiting:
    'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
};
