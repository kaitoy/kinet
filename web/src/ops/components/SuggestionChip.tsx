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
  const normalizedConfidence = Number.isFinite(confidence) ? confidence : 0;
  const confidencePercent = Math.round(Math.max(0, Math.min(1, normalizedConfidence)) * 100);

  return (
    <div className="ops-suggestion-chip">
      <span className="ops-suggestion-meta">
        <span className="ops-suggestion-label">Suggested:</span>{' '}
        <strong className="ops-suggestion-value">{valueLabel}</strong>{' '}
        <span className="ops-suggestion-confidence">{confidencePercent}%</span>
      </span>
      <div className="ops-suggestion-actions">
        <button
          type="button"
          className="btn btn-secondary ops-btn-compact"
          disabled={disabled}
          aria-label={`Accept suggested ${fieldLabel} ${valueLabel}`}
          onClick={onAccept}
        >
          Accept
        </button>
        <button
          type="button"
          className="btn-inline-toggle"
          disabled={disabled}
          aria-label={`Dismiss suggested ${fieldLabel} ${valueLabel}`}
          onClick={onDismiss}
        >
          Dismiss
        </button>
      </div>
    </div>
  );
}
