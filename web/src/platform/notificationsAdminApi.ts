import { apiFetch } from '@/shared/api';
import type {
  NotificationOutboxListResponse,
  NotificationOutboxRecord,
  SendTestEmailResponse,
  SmtpSettingsResponse,
  UpdateSmtpSettingsRequest,
} from '@/shared/types';

/** Query parameters supported by {@link listAdminOutbox}. */
export interface AdminOutboxListParams {
  /** Maximum number of outbox rows to return (`1..=100`, defaults to `20`). */
  limit?: number;
  /** Zero-based row offset for pagination. */
  offset?: number;
  /** Comma-separated sort directive (prefix `-` for descending, e.g. `'-created_at'`). */
  sort?: string;
  /** Repeatable `field:op:value` filter expressions (e.g. `['status:eq:failed']`). */
  filters?: string[];
  /** Optional abort signal to cancel an in-flight request. */
  signal?: AbortSignal;
}

/**
 * Fetches the singleton SMTP configuration without exposing any stored password value.
 */
export function getAdminSmtpSettings(signal?: AbortSignal): Promise<SmtpSettingsResponse> {
  return apiFetch<SmtpSettingsResponse>('/api/v1/admin/notifications/smtp', { signal });
}

/**
 * Partially updates and validates the singleton SMTP configuration.
 * Omit `password` to preserve the stored secret, or pass `null` to clear it.
 */
export function updateAdminSmtpSettings(
  body: UpdateSmtpSettingsRequest,
): Promise<SmtpSettingsResponse> {
  return apiFetch<SmtpSettingsResponse>('/api/v1/admin/notifications/smtp', {
    method: 'PATCH',
    body: JSON.stringify(body),
  });
}

/**
 * Sends a fixed SMTP test email using the saved configuration to the signed-in admin's address.
 */
export function sendAdminSmtpTestEmail(): Promise<SendTestEmailResponse> {
  return apiFetch<SendTestEmailResponse>('/api/v1/admin/notifications/smtp/test', {
    method: 'POST',
  });
}

/**
 * Lists outbound notification outbox records with global per-status counts.
 */
export function listAdminOutbox(
  params: AdminOutboxListParams = {},
): Promise<NotificationOutboxListResponse> {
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
    for (const expr of params.filters) {
      search.append('q', expr);
    }
  }
  const query = search.toString();
  const path = query
    ? `/api/v1/admin/notifications/outbox?${query}`
    : '/api/v1/admin/notifications/outbox';
  return apiFetch<NotificationOutboxListResponse>(path, { signal: params.signal });
}

/**
 * Fetches a single notification outbox record by ID including payload and last error.
 */
export function getAdminOutboxItem(
  id: string,
  signal?: AbortSignal,
): Promise<NotificationOutboxRecord> {
  return apiFetch<NotificationOutboxRecord>(
    `/api/v1/admin/notifications/outbox/${encodeURIComponent(id)}`,
    { signal },
  );
}

/**
 * Manually requeues a dead-letter (`failed`) outbox record after re-verifying eligibility.
 */
export function retryAdminOutboxItem(id: string): Promise<NotificationOutboxRecord> {
  return apiFetch<NotificationOutboxRecord>(
    `/api/v1/admin/notifications/outbox/${encodeURIComponent(id)}/retry`,
    { method: 'POST' },
  );
}

/**
 * Permanently deletes a terminal (`sent` or `failed`) notification outbox record.
 */
export function deleteAdminOutboxItem(id: string): Promise<void> {
  return apiFetch<void>(`/api/v1/admin/notifications/outbox/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}
