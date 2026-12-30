import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import type { CaptchaSettingsResponse } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';
import { CaptchaSettingsView } from '../CaptchaSettingsView';

function makeCaptchaSettings(
  overrides: Partial<CaptchaSettingsResponse> = {},
): CaptchaSettingsResponse {
  return {
    provider: 'none',
    site_key: null,
    secret_key_set: false,
    project_id: null,
    recaptcha_mode: 'checkbox',
    min_score: 0.5,
    updated_at: '2026-12-30T00:00:00Z',
    ...overrides,
  };
}

describe('CaptchaSettingsView', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    setAccessToken('super-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('loads disabled state, configures Turnstile and reCAPTCHA Enterprise, and guards provider switches', async () => {
    let settings = makeCaptchaSettings();
    const patchBodies: Array<Record<string, unknown>> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();

      if (url === '/api/v1/platform/captcha' && method === 'GET') {
        return jsonResponse(settings);
      }
      if (url === '/api/v1/platform/captcha' && method === 'PATCH') {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        patchBodies.push(body);
        settings = {
          ...settings,
          provider:
            typeof body.provider === 'string'
              ? (body.provider as CaptchaSettingsResponse['provider'])
              : settings.provider,
          site_key:
            body.site_key === null
              ? null
              : typeof body.site_key === 'string'
                ? body.site_key
                : settings.site_key,
          secret_key_set:
            body.secret_key === null
              ? false
              : typeof body.secret_key === 'string' && body.secret_key.length > 0
                ? true
                : settings.secret_key_set,
          project_id:
            body.project_id === null
              ? null
              : typeof body.project_id === 'string'
                ? body.project_id
                : settings.project_id,
          recaptcha_mode:
            body.recaptcha_mode === 'checkbox' || body.recaptcha_mode === 'score'
              ? body.recaptcha_mode
              : settings.recaptcha_mode,
          min_score: typeof body.min_score === 'number' ? body.min_score : settings.min_score,
        };
        return jsonResponse(settings);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<CaptchaSettingsView />);

    // Initially disabled: provider fields are hidden.
    await screen.findByLabelText(/captcha provider/i);
    expect(screen.queryByLabelText(/site key/i)).toBeNull();

    // Select Cloudflare Turnstile -> Site Key and Secret Key appear.
    selectRadixOption(/captcha provider/i, 'Cloudflare Turnstile');
    fireEvent.change(screen.getByLabelText(/site key/i), { target: { value: 'ts-site-1' } });
    fireEvent.change(screen.getByLabelText(/secret key/i), { target: { value: 'ts-secret-1' } });
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));

    await waitFor(() => expect(patchBodies).toHaveLength(1));
    expect(patchBodies[0]).toMatchObject({
      provider: 'turnstile',
      site_key: 'ts-site-1',
      secret_key: 'ts-secret-1',
    });
    expect(await screen.findByRole('status')).toBeTruthy();

    // Saved secret shows "Saved" placeholder; Clear checkbox is hidden while an active provider is selected.
    const secretInput = screen.getByLabelText(/^secret key$/i) as HTMLInputElement;
    expect(secretInput.placeholder).toBe('Saved');
    expect(screen.queryByRole('checkbox', { name: /clear saved secret/i })).toBeNull();
    fireEvent.change(screen.getByLabelText(/site key/i), { target: { value: 'ts-site-2' } });
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));

    await waitFor(() => expect(patchBodies).toHaveLength(2));
    expect('secret_key' in patchBodies[1]).toBe(false);
    expect(patchBodies[1].site_key).toBe('ts-site-2');

    // Switching to Google Cloud reCAPTCHA Enterprise warns that a new secret key is required.
    selectRadixOption(/captcha provider/i, 'Google Cloud reCAPTCHA Enterprise');
    expect(screen.getByText(/requires entering a new secret key/i)).toBeTruthy();
    expect(screen.getByLabelText(/project id/i)).toBeTruthy();
    expect(screen.queryByLabelText(/minimum score/i)).toBeNull();

    // Selecting score mode reveals Minimum Score and validates out-of-range input client-side.
    selectRadixOption(/verification mode/i, 'Score (invisible)');
    const minScoreInput = screen.getByLabelText(/minimum score/i);
    fireEvent.change(minScoreInput, { target: { value: '1.5' } });
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));
    expect((await screen.findByRole('alert')).textContent).toMatch(/between 0\.0 and 1\.0/i);
    expect(patchBodies).toHaveLength(2);

    // Fix min_score, provide project ID and new API key -> saves cleanly.
    fireEvent.change(minScoreInput, { target: { value: '0.7' } });
    fireEvent.change(screen.getByLabelText(/project id/i), { target: { value: 'my-gcp-proj' } });
    fireEvent.change(screen.getByLabelText(/api key/i), { target: { value: 'gcp-key-1' } });
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));

    await waitFor(() => expect(patchBodies).toHaveLength(3));
    expect(patchBodies[2]).toMatchObject({
      provider: 'recaptcha_enterprise',
      project_id: 'my-gcp-proj',
      recaptcha_mode: 'score',
      min_score: 0.7,
      secret_key: 'gcp-key-1',
    });

    // Disabling and checking "Clear saved secret" sends secret_key: null.
    selectRadixOption(/captcha provider/i, 'Disabled (None)');
    const clearCheckbox = screen.getByRole('checkbox', { name: /clear saved secret/i });
    fireEvent.click(clearCheckbox);
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));

    await waitFor(() => expect(patchBodies).toHaveLength(4));
    expect(patchBodies[3].provider).toBe('none');
    expect(patchBodies[3].secret_key).toBeNull();
  });

  it('warns that a new secret key is required when enabling a provider from Disabled with a retained secret', async () => {
    globalThis.fetch = vi.fn(async () =>
      jsonResponse(
        makeCaptchaSettings({
          provider: 'none',
          site_key: 'old-ts-site',
          secret_key_set: true,
        }),
      ),
    ) as typeof fetch;

    render(<CaptchaSettingsView />);
    await screen.findByLabelText(/captcha provider/i);
    // Clear checkbox is visible while Disabled (None) with a saved secret.
    expect(screen.getByRole('checkbox', { name: /clear saved secret/i })).toBeTruthy();

    selectRadixOption(/captcha provider/i, 'hCaptcha');
    const warning = screen.getByText(/requires entering a new secret key/i);
    expect(warning).toBeTruthy();
    expect(warning.className).toContain('--color-waiting-fg');
    expect(warning.className).not.toContain('--color-warning-fg');
    expect(screen.queryByRole('checkbox', { name: /clear saved secret/i })).toBeNull();
  });
});
