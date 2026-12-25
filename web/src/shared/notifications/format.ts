import type { NotificationType } from '@/shared/types';

/** Base polling interval in milliseconds for unread notification checks (10 seconds). */
export const NOTIFICATION_POLL_BASE_MS = 10_000;

/** Upper bound of uniform random jitter in milliseconds added to each poll interval (2 seconds). */
export const NOTIFICATION_POLL_JITTER_MS = 2_000;

/**
 * Computes the next poll delay in milliseconds as `10_000 + floor(clampedRandom * 2_000)`.
 *
 * Clamps the random sample to `[0, 1)` so the resulting delay is strictly in `[10_000, 12_000)`.
 */
export function computeNextPollDelayMs(randomFn: () => number = Math.random): number {
  const raw = randomFn();
  const clamped = Number.isFinite(raw) ? Math.min(Math.max(raw, 0), 1 - Number.EPSILON) : 0;
  return NOTIFICATION_POLL_BASE_MS + Math.floor(clamped * NOTIFICATION_POLL_JITTER_MS);
}

/** Human-readable display labels for each {@link NotificationType}. */
export const NOTIFICATION_TYPE_LABELS: Record<NotificationType, string> = {
  ticket_created: 'Ticket created',
  ticket_assigned: 'Assigned to you',
  ticket_group_assigned: 'Group assigned',
  ticket_status_changed: 'Status changed',
  public_comment_added: 'Public comment',
  internal_comment_added: 'Internal note',
  priority_escalated: 'Priority escalated',
};

/** Concise human-readable descriptions shown alongside email preference switches. */
export const NOTIFICATION_TYPE_DESCRIPTIONS: Record<NotificationType, string> = {
  ticket_created: 'When a new ticket is created for your account or queue.',
  ticket_assigned: 'When a ticket is assigned directly to you.',
  ticket_group_assigned: 'When a ticket is assigned to one of your operator groups.',
  ticket_status_changed: 'When a ticket you follow or requested changes status.',
  public_comment_added: 'When a new public reply is posted on a ticket.',
  internal_comment_added: 'When an internal operator note is added to a ticket.',
  priority_escalated: 'When a ticket priority is raised to a higher urgency level.',
};

/** Returns the human-readable display label for a notification event type. */
export function formatNotificationTypeLabel(type: NotificationType): string {
  return NOTIFICATION_TYPE_LABELS[type] ?? type;
}

/**
 * Formats an ISO-8601 timestamp as a compact relative string (`just now`, `Nm ago`, `Nh ago`,
 * `Nd ago`) or `YYYY-MM-DD` for timestamps 7 or more days old.
 */
export function formatNotificationRelativeTime(isoTimestamp: string): string {
  const ms = Date.parse(isoTimestamp);
  if (Number.isNaN(ms)) {
    return isoTimestamp;
  }

  const diffMs = Date.now() - ms;
  if (diffMs < 60_000) {
    return 'just now';
  }

  const diffMinutes = Math.floor(diffMs / 60_000);
  if (diffMinutes < 60) {
    return `${diffMinutes}m ago`;
  }

  const diffHours = Math.floor(diffMinutes / 60);
  if (diffHours < 24) {
    return `${diffHours}h ago`;
  }

  const diffDays = Math.floor(diffHours / 24);
  if (diffDays < 7) {
    return `${diffDays}d ago`;
  }

  return new Date(ms).toISOString().slice(0, 10);
}

/**
 * Formats an ISO-8601 timestamp as a locale-aware full date and time string for tooltips.
 * Falls back to the raw input if the timestamp cannot be parsed.
 */
export function formatNotificationFullTimestamp(isoTimestamp: string): string {
  const date = new Date(isoTimestamp);
  if (Number.isNaN(date.getTime())) {
    return isoTimestamp;
  }
  return date.toLocaleString();
}
