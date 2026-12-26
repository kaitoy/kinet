/**
 * Formats an ISO-8601 timestamp as a locale-aware full date and time, `'—'` when there is none.
 * Falls back to the raw input if the timestamp cannot be parsed.
 */
export function formatTimestamp(isoTimestamp: string | null | undefined): string {
  if (!isoTimestamp) {
    return '—';
  }
  const parsed = Date.parse(isoTimestamp);
  if (Number.isNaN(parsed)) {
    return isoTimestamp;
  }
  return new Date(parsed).toLocaleString();
}
