import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import type { CurrentUser, SmtpSettingsResponse } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';
import { SmtpSettingsView } from '../SmtpSettingsView';

const ADMIN_USER: CurrentUser = {
  id: '01950000-0000-7000-8000-000000000001',
  display_name: 'Ada Admin',
  email: 'ada@kinet.local',
  role: 'super_admin',
  is_active: true,
  avatar_style: 'emblem',
};

vi.mock('@/auth/AuthContext', () => ({
  useAuth: () => ({
    user: ADMIN_USER,
  }),
}));

function makeSmtpSettings(overrides: Partial<SmtpSettingsResponse> = {}): SmtpSettingsResponse {
  return {
    enabled: true,
    host: 'smtp.kinet.local',
    port: 587,
    security: 'starttls',
    username: 'mailer',
    password_set: true,
    from_email: 'noreply@kinet.local',
    from_name: 'kinet ITSM',
    app_base_url_configured: false,
    updated_at: '2026-12-25T10:00:00Z',
    ...overrides,
  };
}

describe('SmtpSettingsView', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    vi.clearAllMocks();
    clearAuthSession();
    setAccessToken('admin-token');
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('loads_and_saves_smtp_settings_preserving_and_clearing_password', async () => {
    let settings = makeSmtpSettings({ password_set: true, app_base_url_configured: false });
    const patchBodies: Array<Record<string, unknown>> = [];

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();

      if (url === '/api/v1/admin/notifications/smtp' && method === 'GET') {
        return jsonResponse(settings);
      }

      if (url === '/api/v1/admin/notifications/smtp' && method === 'PATCH') {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        patchBodies.push(body);
        settings = {
          ...settings,
          enabled: typeof body.enabled === 'boolean' ? body.enabled : settings.enabled,
          host: body.host === null ? null : typeof body.host === 'string' ? body.host : settings.host,
          port: typeof body.port === 'number' ? body.port : settings.port,
          security:
            body.security === 'none' || body.security === 'starttls' || body.security === 'ssl'
              ? body.security
              : settings.security,
          username:
            body.username === null
              ? null
              : typeof body.username === 'string'
                ? body.username
                : settings.username,
          password_set:
            body.password === null
              ? false
              : typeof body.password === 'string' && body.password.length > 0
                ? true
                : settings.password_set,
          from_email:
            body.from_email === null
              ? null
              : typeof body.from_email === 'string'
                ? body.from_email
                : settings.from_email,
          from_name:
            body.from_name === null
              ? null
              : typeof body.from_name === 'string'
                ? body.from_name
                : settings.from_name,
        };
        return jsonResponse(settings);
      }

      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<SmtpSettingsView />);

    // Displays saved password placeholder and APP_BASE_URL info alert.
    const passwordInput = (await screen.findByLabelText(/smtp password/i)) as HTMLInputElement;
    expect(passwordInput.placeholder).toBe('Saved');
    expect(screen.getByText(/APP_BASE_URL/)).toBeTruthy();

    // Update security (strengthening starttls -> ssl) and from_name without changing host/port/username -> omits `password` key.
    fireEvent.change(screen.getByLabelText(/from name/i), { target: { value: 'kinet Support' } });
    selectRadixOption(/security/i, 'SSL/TLS');
    expect(screen.queryByText(/requires re-entering or clearing the saved password/i)).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));

    await waitFor(() => {
      expect(patchBodies).toHaveLength(1);
    });
    expect('password' in patchBodies[0]).toBe(false);
    expect(patchBodies[0].from_name).toBe('kinet Support');
    expect(patchBodies[0].security).toBe('ssl');
    expect(await screen.findByRole('status')).toBeTruthy();

    // Changing port while a password is saved shows the password re-entry reminder until cleared or re-entered.
    fireEvent.change(screen.getByLabelText(/smtp port/i), { target: { value: '465' } });
    expect(screen.getByText(/requires re-entering or clearing the saved password/i)).toBeTruthy();

    // Check "Clear saved password" -> disables/clears input, dismisses reminder, and sends `password: null`.
    const clearCheckbox = screen.getByRole('checkbox', { name: /clear saved password/i });
    fireEvent.click(clearCheckbox);
    expect(passwordInput.disabled).toBe(true);
    expect(passwordInput.value).toBe('');
    expect(screen.queryByText(/requires re-entering or clearing the saved password/i)).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));
    await waitFor(() => {
      expect(patchBodies).toHaveLength(2);
    });
    expect(patchBodies[1].password).toBeNull();
    expect('password' in patchBodies[1]).toBe(true);

    // After clearing password, checkbox is gone and placeholder is no longer "Saved".
    await waitFor(() => {
      expect(screen.queryByRole('checkbox', { name: /clear saved password/i })).toBeNull();
    });
    expect(passwordInput.disabled).toBe(false);
    expect(passwordInput.placeholder).not.toBe('Saved');

    // Typing a new password sends `password: "new-secret"`.
    fireEvent.change(passwordInput, { target: { value: 'new-secret' } });
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));
    await waitFor(() => {
      expect(patchBodies).toHaveLength(3);
    });
    expect(patchBodies[2].password).toBe('new-secret');

    // After saving, password input clears and shows "Saved" again.
    await waitFor(() => {
      expect(passwordInput.value).toBe('');
      expect(passwordInput.placeholder).toBe('Saved');
    });
  });

  it('sends_test_email_to_current_admin_and_reports_result', async () => {
    let shouldFailTest = false;
    let testCalls = 0;

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();

      if (url === '/api/v1/admin/notifications/smtp' && method === 'GET') {
        return jsonResponse(makeSmtpSettings({ enabled: true, app_base_url_configured: true }));
      }

      if (url === '/api/v1/admin/notifications/smtp/test' && method === 'POST') {
        testCalls += 1;
        if (shouldFailTest) {
          return jsonResponse(
            { code: 'bad_gateway', message: 'failed to send test email via the configured SMTP relay' },
            502,
          );
        }
        return jsonResponse({ sent_to: ADMIN_USER.email });
      }

      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<SmtpSettingsView />);

    const sendTestBtn = (await screen.findByRole('button', {
      name: /send test email/i,
    })) as HTMLButtonElement;
    expect(sendTestBtn.disabled).toBe(false);
    expect(screen.getByText(new RegExp(ADMIN_USER.email, 'i'))).toBeTruthy();
    expect(screen.getByText(/uses saved settings/i)).toBeTruthy();

    fireEvent.click(sendTestBtn);
    await waitFor(() => {
      expect(testCalls).toBe(1);
    });
    const status = await screen.findByRole('status');
    expect(status.textContent).toContain(ADMIN_USER.email);

    // Displays destructive alert on relay failure.
    shouldFailTest = true;
    fireEvent.click(sendTestBtn);
    await waitFor(() => {
      expect(testCalls).toBe(2);
    });
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('failed to send test email via the configured SMTP relay');
  });

  it('disables Send Test Email when SMTP delivery is disabled in saved settings', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/admin/notifications/smtp') {
        return jsonResponse(makeSmtpSettings({ enabled: false, app_base_url_configured: true }));
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(<SmtpSettingsView />);

    const sendTestBtn = (await screen.findByRole('button', {
      name: /send test email/i,
    })) as HTMLButtonElement;
    expect(sendTestBtn.disabled).toBe(true);
  });
});
