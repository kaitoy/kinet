import { apiFetch } from '@/shared/api';
import type {
  MarkAllReadResponse,
  NotificationListResponse,
  NotificationPreferenceItem,
  NotificationPreferencesResponse,
  NotificationRecord,
} from '@/shared/types';

/** Query options accepted by `GET /api/v1/notifications`. */
export interface ListNotificationsParams {
  /** Page size (`1..=1000`). */
  limit?: number;
  /** Zero-based record offset. */
  offset?: number;
  /** Sort specification (e.g., `'-created_at'`). */
  sort?: string;
  /** Repeatable `field:op:value` filter expressions (e.g., `'read:eq:false'`). */
  filters?: readonly string[];
}

/** Serializes {@link ListNotificationsParams} into a URL query string without a leading `?`. */
export function buildNotificationsQuery(params?: ListNotificationsParams): string {
  if (!params) {
    return '';
  }

  const search = new URLSearchParams();
  if (params.limit !== undefined) {
    search.set('limit', String(params.limit));
  }
  if (params.offset !== undefined) {
    search.set('offset', String(params.offset));
  }
  if (params.sort) {
    search.set('s', params.sort);
  }
  if (params.filters) {
    for (const filter of params.filters) {
      if (filter) {
        search.append('q', filter);
      }
    }
  }
  return search.toString();
}

/** Fetches a paginated list of notifications and the unread count for the authenticated user. */
export async function listNotifications(
  params?: ListNotificationsParams,
  signal?: AbortSignal,
): Promise<NotificationListResponse> {
  const query = buildNotificationsQuery(params);
  const path = query ? `/api/v1/notifications?${query}` : '/api/v1/notifications';
  return apiFetch<NotificationListResponse>(path, signal ? { signal } : undefined);
}

/** Updates the read state of a single notification via `PATCH /api/v1/notifications/{id}`. */
export async function updateNotificationRead(
  id: string,
  read: boolean,
): Promise<NotificationRecord> {
  return apiFetch<NotificationRecord>(`/api/v1/notifications/${encodeURIComponent(id)}`, {
    method: 'PATCH',
    body: JSON.stringify({ read }),
  });
}

/** Marks all unread notifications for the authenticated user as read. */
export async function markAllNotificationsRead(): Promise<MarkAllReadResponse> {
  return apiFetch<MarkAllReadResponse>('/api/v1/notifications/read-all', {
    method: 'POST',
  });
}

/** Permanently deletes a single notification belonging to the authenticated user. */
export async function deleteNotification(id: string): Promise<void> {
  await apiFetch<void>(`/api/v1/notifications/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

/** Fetches the authenticated user's email notification preferences and global delivery flag. */
export async function getNotificationPreferences(
  signal?: AbortSignal,
): Promise<NotificationPreferencesResponse> {
  return apiFetch<NotificationPreferencesResponse>(
    '/api/v1/notifications/preferences',
    signal ? { signal } : undefined,
  );
}

/** Updates one or more email notification preferences for the authenticated user. */
export async function updateNotificationPreferences(
  items: readonly NotificationPreferenceItem[],
): Promise<NotificationPreferencesResponse> {
  return apiFetch<NotificationPreferencesResponse>('/api/v1/notifications/preferences', {
    method: 'PATCH',
    body: JSON.stringify({ items }),
  });
}
