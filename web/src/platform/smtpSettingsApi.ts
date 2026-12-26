import { apiFetch } from '@/shared/api';
import type {
  SendTestEmailResponse,
  SmtpSettingsResponse,
  UpdateSmtpSettingsRequest,
} from '@/shared/types';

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
