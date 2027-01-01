import { Sparkles } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { TONE_CLASSES } from '@/lib/tones';
import { cn } from '@/lib/utils';

/**
 * Props for {@link SuggestionChip}.
 */
export interface SuggestionChipProps {
  /** Human-readable label for the target field (e.g., `'Priority'`, `'Severity'`). */
  fieldLabel: string;
  /** Formatted suggestion value shown inline (e.g., `'Urgent'`, `'Sev1'`). */
  valueLabel: string;
  /** Calibrated confidence score in `[0.0, 1.0]`. */
  confidence: number;
  /** Disables Accept and Dismiss controls when `true`. */
  disabled?: boolean;
  /** Callback invoked when the operator accepts the suggestion. */
  onAccept: () => void;
  /** Callback invoked when the operator dismisses the suggestion. */
  onDismiss: () => void;
}

/**
 * Formats a confidence score in `[0, 1]` as a rounded percentage string (e.g., `'85%'`).
 * Non-finite inputs default to `'0%'` and finite values outside `[0, 1]` are clamped.
 */
export function formatConfidencePercent(confidence: number): string {
  const normalized = Number.isFinite(confidence) ? confidence : 0;
  const clamped = Math.max(0, Math.min(1, normalized));
  return `${Math.round(clamped * 100)}%`;
}

/**
 * Compact inline banner displaying a Decision API field suggestion with confidence percentage
 * and accessible Accept / Dismiss actions.
 */
export function SuggestionChip({
  fieldLabel,
  valueLabel,
  confidence,
  disabled = false,
  onAccept,
  onDismiss,
}: SuggestionChipProps) {
  const confidencePercentLabel = formatConfidencePercent(confidence);

  return (
    <div
      className={cn(
        TONE_CLASSES.accent,
        'mt-1 flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 rounded-md border px-2.5 py-1.5 text-[0.8125rem]',
      )}
    >
      <span className="inline-flex min-w-0 flex-wrap items-center gap-1.5">
        <Sparkles className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span className="font-semibold">Suggested:</span>{' '}
        <strong className="font-bold">{valueLabel}</strong>{' '}
        <span className="rounded-full border border-[var(--color-accent-border)] bg-card px-1.5 py-0.5 font-mono text-[0.71875rem] leading-tight font-semibold text-[var(--color-on-accent-soft)] tabular-nums">
          {confidencePercentLabel}
        </span>
      </span>
      <div className="inline-flex flex-wrap items-center gap-1.5">
        <Button
          type="button"
          variant="secondary"
          size="compact"
          disabled={disabled}
          aria-label={`Accept suggested ${fieldLabel} ${valueLabel}`}
          onClick={onAccept}
        >
          Accept
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="compact"
          disabled={disabled}
          aria-label={`Dismiss suggested ${fieldLabel} ${valueLabel}`}
          onClick={onDismiss}
        >
          Dismiss
        </Button>
      </div>
    </div>
  );
}
