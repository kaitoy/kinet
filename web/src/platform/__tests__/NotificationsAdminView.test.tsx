import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import type {
  CurrentUser,
  NotificationOutboxListResponse,
  NotificationOutboxRecord,
  SmtpSettingsResponse,
} from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';
import { NotificationsAdminView } from '../NotificationsAdminView';

const ADMIN_USER: CurrentUser = {
  id: '01950000-0000-7000-8000-000000000001',
  display_name: 'Ada Admin',
  email: 'ada@kinet.local',
  role: 'admin',
  is_active: true,
  avatar_style: 'emblem',
};

vi.mock('@/auth/AuthContext', () => ({
  useAuth: () => ({
    user: ADMIN_USER,
  }),
}));

function activateTab(name: RegExp | string) {
  const tab = screen.getByRole('tab', { name });
  fireEvent.mouseDown(tab, { button: 0 });
  fireEvent.click(tab);
}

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

function makeOutboxRecord(
  overrides: Partial<NotificationOutboxRecord> = {},
): NotificationOutboxRecord {
  return {
    id: '01950000-0000-7000-8000-00000000a001',
    channel: 'email',
    notification_id: '01950000-0000-7000-8000-00000000b001',
    ticket_id: '01950000-0000-7000-8000-00000000c001',
    recipient_user_id: '01950000-0000-7000-8000-000000000010',
    notification_type: 'ticket_assigned',
    recipient: 'ops-alice@kinet.local',
    subject: '[INC-101] Assigned: Checkout API 502 spike',
    payload: {
      body: 'Hello Alice,\n\nTicket INC-101 has been assigned to you.',
      message_id: '<notif-101@kinet.local>',
      in_reply_to: '<ticket-101@kinet.local>',
      references: ['<ticket-101@kinet.local>'],
      deep_link: 'https://kinet.local/ops/tickets/01950000-0000-7000-8000-00000000c001',
    },
    status: 'failed',
    attempts: 5,
    max_attempts: 5,
    next_attempt_at: '2026-12-25T12:00:00Z',
    lease_expires_at: null,
    last_error: '550 5.1.1 Mailbox unavailable',
    sent_at: null,
    created_at: '2026-12-25T11:00:00Z',
    updated_at: '2026-12-25T11:45:00Z',
    ...overrides,
  };
}

describe('NotificationsAdminView', () => {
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

    const onBack = vi.fn();
    render(<NotificationsAdminView onBack={onBack} />);

    // Displays saved password placeholder and APP_BASE_URL info alert.
    const passwordInput = (await screen.findByLabelText(/smtp password/i)) as HTMLInputElement;
    expect(passwordInput.placeholder).toBe('Saved');
    expect(screen.getByText(/APP_BASE_URL/)).toBeTruthy();

    // Update security and port, save without typing a password -> omits `password` key.
    fireEvent.change(screen.getByLabelText(/smtp port/i), { target: { value: '465' } });
    selectRadixOption(/security/i, 'SSL/TLS');
    fireEvent.click(screen.getByRole('button', { name: /save settings/i }));

    await waitFor(() => {
      expect(patchBodies).toHaveLength(1);
    });
    expect('password' in patchBodies[0]).toBe(false);
    expect(patchBodies[0].port).toBe(465);
    expect(patchBodies[0].security).toBe('ssl');
    expect(await screen.findByRole('status')).toBeTruthy();

    // Check "Clear saved password" -> disables/clears input and sends `password: null`.
    const clearCheckbox = screen.getByRole('checkbox', { name: /clear saved password/i });
    fireEvent.click(clearCheckbox);
    expect(passwordInput.disabled).toBe(true);
    expect(passwordInput.value).toBe('');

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

    fireEvent.click(screen.getByRole('button', { name: /back to tickets/i }));
    expect(onBack).toHaveBeenCalledTimes(1);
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

    render(<NotificationsAdminView onBack={vi.fn()} />);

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

    render(<NotificationsAdminView onBack={vi.fn()} />);

    const sendTestBtn = (await screen.findByRole('button', {
      name: /send test email/i,
    })) as HTMLButtonElement;
    expect(sendTestBtn.disabled).toBe(true);
  });

  it('lists_filters_inspects_retries_and_deletes_outbox_deliveries', async () => {
    const failedRow = makeOutboxRecord();
    const sentRow = makeOutboxRecord({
      id: '01950000-0000-7000-8000-00000000a002',
      notification_type: 'public_comment_added',
      recipient: 'requester@example.com',
      subject: '[INC-101] New public reply',
      payload: {
        body: 'We are looking into the issue.',
        message_id: '<notif-102@kinet.local>',
      },
      status: 'sent',
      attempts: 1,
      last_error: null,
      sent_at: '2026-12-25T11:30:00Z',
    });

    const requestedUrls: string[] = [];
    const retriedIds: string[] = [];
    const deletedIds: string[] = [];
    let shouldFailRetryConflict = false;

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = (init?.method ?? 'GET').toUpperCase();
      requestedUrls.push(`${method} ${url}`);

      if (url === '/api/v1/admin/notifications/smtp' && method === 'GET') {
        return jsonResponse(makeSmtpSettings({ app_base_url_configured: true }));
      }

      if (url.startsWith('/api/v1/admin/notifications/outbox') && method === 'GET') {
        const parsed = new URL(url, 'http://localhost');
        const qFilters = parsed.searchParams.getAll('q');
        const onlyFailed = qFilters.includes('status:eq:failed');
        const items = onlyFailed ? [failedRow] : [failedRow, sentRow];
        const response: NotificationOutboxListResponse = {
          items,
          total: items.length,
          pending_count: 3,
          sending_count: 1,
          sent_count: 1,
          failed_count: 1,
          limit: 20,
          offset: Number(parsed.searchParams.get('offset') ?? 0),
        };
        return jsonResponse(response);
      }

      const retryMatch = url.match(/^\/api\/v1\/admin\/notifications\/outbox\/([^/?]+)\/retry$/);
      if (retryMatch && method === 'POST') {
        const id = decodeURIComponent(retryMatch[1]);
        retriedIds.push(id);
        if (shouldFailRetryConflict) {
          return jsonResponse(
            {
              code: 'conflict',
              message: 'recipient is no longer eligible to receive this notification',
            },
            409,
          );
        }
        return jsonResponse({ ...failedRow, status: 'pending', attempts: 0, last_error: null });
      }

      const deleteMatch = url.match(/^\/api\/v1\/admin\/notifications\/outbox\/([^/?]+)$/);
      if (deleteMatch && method === 'DELETE') {
        deletedIds.push(decodeURIComponent(deleteMatch[1]));
        return jsonResponse(undefined, 204);
      }

      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    });
    globalThis.fetch = fetchMock as typeof fetch;

    render(<NotificationsAdminView onBack={vi.fn()} />);

    // Wait for SMTP tab to settle, then switch to Delivery Queue tab.
    await screen.findByLabelText(/smtp host/i);
    activateTab(/delivery queue/i);

    const table = await screen.findByRole('table', { name: /delivery queue/i });
    expect(within(table).getByText('ops-alice@kinet.local')).toBeTruthy();
    expect(within(table).getByText('requester@example.com')).toBeTruthy();

    // Status summary filter pills show live counts (All = 3+1+1+1 = 6).
    expect(screen.getByRole('button', { name: /^all\s*6$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^failed\s*1$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^pending\s*3$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^sending\s*1$/i })).toBeTruthy();
    expect(screen.getByRole('button', { name: /^sent\s*1$/i })).toBeTruthy();

    // Click Failed filter pill -> issues q=status:eq:failed.
    fireEvent.click(screen.getByRole('button', { name: /^failed\s*1$/i }));
    await waitFor(() => {
      expect(
        requestedUrls.some(
          (entry) =>
            entry.startsWith('GET /api/v1/admin/notifications/outbox?') &&
            entry.includes('q=status%3Aeq%3Afailed'),
        ),
      ).toBe(true);
    });
    await waitFor(() => {
      expect(within(table).queryByText('requester@example.com')).toBeNull();
    });

    // Open Inspect dialog -> shows last_error, threading headers, and plain-text body.
    const failedTr = within(table).getAllByTestId('data-table-row')[0];
    fireEvent.click(within(failedTr).getByRole('button', { name: /inspect/i }));

    const inspectDialog = await screen.findByRole('dialog');
    expect(within(inspectDialog).getByText(/550 5\.1\.1 Mailbox unavailable/)).toBeTruthy();
    expect(within(inspectDialog).getByText(/Ticket INC-101 has been assigned to you\./)).toBeTruthy();
    expect(within(inspectDialog).getByText('<notif-101@kinet.local>')).toBeTruthy();
    expect(within(inspectDialog).getAllByText('<ticket-101@kinet.local>')).toHaveLength(2);

    // Close inspect dialog.
    fireEvent.click(within(inspectDialog).getByRole('button', { name: /^close$/i }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).toBeNull();
    });

    // Click Retry -> POST .../retry.
    fireEvent.click(within(failedTr).getByRole('button', { name: /retry/i }));
    await waitFor(() => {
      expect(retriedIds).toEqual([failedRow.id]);
    });
    expect(await screen.findByRole('status')).toBeTruthy();

    // Retry conflict surfaces destructive alert.
    shouldFailRetryConflict = true;
    fireEvent.click(within(failedTr).getByRole('button', { name: /retry/i }));
    await waitFor(() => {
      expect(retriedIds).toEqual([failedRow.id, failedRow.id]);
    });
    const conflictAlert = await screen.findByRole('alert');
    expect(conflictAlert.textContent).toContain(
      'recipient is no longer eligible to receive this notification',
    );

    // Click Delete -> AlertDialog confirmation -> DELETE .../{id}.
    fireEvent.click(within(failedTr).getByRole('button', { name: /delete/i }));
    const confirmDialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(confirmDialog).getByRole('button', { name: /^delete$/i }));
    await waitFor(() => {
      expect(deletedIds).toEqual([failedRow.id]);
    });
  });
});
