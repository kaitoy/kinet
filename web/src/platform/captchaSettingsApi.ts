import { apiFetch } from '@/shared/api';
import type {
  CaptchaSettingsResponse,
  UpdateCaptchaSettingsRequest,
} from '@/shared/types';

/**
 * Fetches the singleton platform sign-up CAPTCHA settings without exposing any stored secret key.
 */
export function getPlatformCaptchaSettings(
  signal?: AbortSignal,
): Promise<CaptchaSettingsResponse> {
  return apiFetch<CaptchaSettingsResponse>('/api/v1/platform/captcha', { signal });
}

/**
 * Partially updates and validates the singleton platform sign-up CAPTCHA settings.
 * Omit `secret_key` to preserve the stored secret, or pass `null` to clear it.
 */
export function updatePlatformCaptchaSettings(
  body: UpdateCaptchaSettingsRequest,
): Promise<CaptchaSettingsResponse> {
  return apiFetch<CaptchaSettingsResponse>('/api/v1/platform/captcha', {
    method: 'PATCH',
    body: JSON.stringify(body),
  });
}
