import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '../../App';
import { clearAuthSession, getAccessToken, setPendingLogout } from '../../shared/api';
import { readLastTenant } from '../lastTenant';
import { jsonResponse } from '@/test-utils/apiResponse';

const ENROLL_SECRET = 'JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP';
const ENROLL_URI = `otpauth://totp/kinet:acme/bob%40kinet.local?secret=${ENROLL_SECRET}&issuer=kinet&algorithm=SHA1&digits=6&period=30`;

function makeSession(accessToken: string) {
  return {
    access_token: accessToken,
    token_type: 'Bearer',
    expires_in: 900,
    user: {
      id: '01950000-0000-7000-8000-000000000030',
      display_name: 'Bob Requester',
      email: 'bob@kinet.local',
      role: 'requester',
      avatar_style: 'emblem',
      totp_enabled: true,
      totp_enrolled: true,
      totp_required_by_tenant: false,
    },
    tenant: {
      id: '01950000-0000-7000-8000-000000000001',
      slug: 'acme',
      display_name: 'Acme',
    },
    attachments: {
      enabled: false,
      max_bytes: 10485760,
      part_bytes: 5242880,
      single_upload_max_bytes: 10485760,
    },
  };
}

async function submitCredentials(tenant: string, email: string, password: string) {
  const emailInput = await screen.findByLabelText(/email/i);
  const passwordInput = screen.getByLabelText(/^password$/i);
  fireEvent.change(screen.getByLabelText(/tenant/i), { target: { value: tenant } });
  fireEvent.change(emailInput, { target: { value: email } });
  fireEvent.change(passwordInput, { target: { value: password } });
  fireEvent.click(screen.getByRole('button', { name: /^sign in$/i }));
}

describe('LoginPage two-step TOTP authentication', () => {
  const originalFetch = globalThis.fetch;
  const originalClipboard = navigator.clipboard;

  beforeEach(() => {
    clearAuthSession();
    setPendingLogout(false);
    window.localStorage.clear();
    delete document.documentElement.dataset.workspace;
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    setPendingLogout(false);
    window.localStorage.clear();
    delete document.documentElement.dataset.workspace;
    globalThis.fetch = originalFetch;
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: originalClipboard,
    });
    vi.restoreAllMocks();
  });

  it('renders enroll step with SVG QR code, formatted manual key, copy button, remember-device checkbox, and completes sign-in via POST /api/v1/auth/login/totp', async () => {
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });

    const requestedUrls: string[] = [];
    let totpPayload: unknown = null;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      requestedUrls.push(url);
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: false });
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({
          totp_required: true,
          mode: 'enroll',
          otpauth_uri: ENROLL_URI,
          secret: ENROLL_SECRET,
          expires_in: 300,
        });
      }
      if (url === '/api/v1/auth/login/totp') {
        expect(init?.method).toBe('POST');
        expect(init?.credentials).toBe('include');
        totpPayload = JSON.parse(String(init?.body));
        return jsonResponse(makeSession('totp-enrolled-token'));
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await submitCredentials(' Acme ', 'bob@kinet.local', 'correct-horse-battery');

    const heading = await screen.findByRole('heading', {
      name: /set up two-factor authentication/i,
    });
    expect(heading).toBeTruthy();
    expect(getAccessToken()).toBeNull();
    expect(readLastTenant()).toBe('');

    // QR SVG rendered without dangerouslySetInnerHTML
    const qrSvg = screen.getByRole('img', { name: /authenticator qr code/i });
    expect(qrSvg.tagName.toLowerCase()).toBe('svg');
    expect(qrSvg.querySelector('path')?.getAttribute('d')).toBeTruthy();

    // Formatted manual key in 4-character blocks + copy button
    expect(screen.getByText('JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /copy key/i }));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(ENROLL_SECRET);
      expect(screen.getByRole('button', { name: /copied/i })).toBeTruthy();
    });

    // TOTP input is accessible, numeric, one-time-code, and auto-focused
    const codeInput = screen.getByLabelText(/verification code/i) as HTMLInputElement;
    expect(codeInput.id).toBe('login-totp-code');
    expect(codeInput.inputMode).toBe('numeric');
    expect(codeInput.autocomplete).toBe('one-time-code');
    expect(codeInput.maxLength).toBe(12);
    expect(document.activeElement).toBe(codeInput);

    // Client-side validation rejects non-6-digit codes without submitting
    fireEvent.change(codeInput, { target: { value: '123' } });
    fireEvent.click(screen.getByRole('button', { name: /verify & sign in/i }));
    expect(screen.getByText('Enter a 6-digit verification code.')).toBeTruthy();
    expect(codeInput.getAttribute('aria-invalid')).toBe('true');
    expect(document.activeElement).toBe(codeInput);
    expect(requestedUrls).not.toContain('/api/v1/auth/login/totp');

    // Accepts spaced 6-digit code + remember device checkbox
    fireEvent.change(codeInput, { target: { value: '123 456' } });
    expect(codeInput.getAttribute('aria-invalid')).toBe('false');
    fireEvent.click(screen.getByRole('checkbox', { name: /remember this device for 30 days/i }));
    fireEvent.click(screen.getByRole('button', { name: /verify & sign in/i }));

    await screen.findByRole('heading', { name: /requester portal/i });
    expect(totpPayload).toEqual({ code: '123456', remember_device: true });
    expect(getAccessToken()).toBe('totp-enrolled-token');
    expect(readLastTenant()).toBe('acme');
  });

  it('renders verify step without QR/secret and submits remember_device flag', async () => {
    let totpPayload: unknown = null;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: false });
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({
          totp_required: true,
          mode: 'verify',
          expires_in: 300,
        });
      }
      if (url === '/api/v1/auth/login/totp') {
        totpPayload = JSON.parse(String(init?.body));
        return jsonResponse(makeSession('totp-verified-token'));
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await submitCredentials('acme', 'bob@kinet.local', 'correct-horse-battery');

    const heading = await screen.findByRole('heading', { name: /^two-factor authentication$/i });
    expect(heading).toBeTruthy();
    expect(screen.queryByRole('img', { name: /authenticator qr code/i })).toBeNull();
    expect(screen.queryByText(/manual setup key/i)).toBeNull();

    const codeInput = screen.getByLabelText(/verification code/i);
    expect(document.activeElement).toBe(codeInput);
    fireEvent.change(codeInput, { target: { value: '654321' } });
    fireEvent.click(screen.getByRole('button', { name: /verify & sign in/i }));

    await screen.findByRole('heading', { name: /requester portal/i });
    expect(totpPayload).toEqual({ code: '654321', remember_device: false });
    expect(getAccessToken()).toBe('totp-verified-token');
  });

  it('keeps user on TOTP step on 401 totp_invalid without calling /api/v1/auth/refresh', async () => {
    let refreshCount = 0;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        refreshCount += 1;
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: false });
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({
          totp_required: true,
          mode: 'verify',
          expires_in: 300,
        });
      }
      if (url === '/api/v1/auth/login/totp') {
        return jsonResponse(
          { code: 'totp_invalid', message: 'Invalid verification code' },
          401,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await submitCredentials('acme', 'bob@kinet.local', 'correct-horse-battery');
    await screen.findByRole('heading', { name: /^two-factor authentication$/i });
    const refreshesBeforeTotp = refreshCount;

    fireEvent.change(screen.getByLabelText(/verification code/i), { target: { value: '000000' } });
    fireEvent.click(screen.getByRole('button', { name: /verify & sign in/i }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/invalid verification code\. please try again\./i);
    expect(screen.getByRole('heading', { name: /^two-factor authentication$/i })).toBeTruthy();
    expect(refreshCount).toBe(refreshesBeforeTotp);
  });

  it('returns user to password step with expiry message on 401 totp_challenge_expired', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: false });
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({
          totp_required: true,
          mode: 'verify',
          expires_in: 300,
        });
      }
      if (url === '/api/v1/auth/login/totp') {
        return jsonResponse(
          { code: 'totp_challenge_expired', message: 'Challenge expired' },
          401,
        );
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await submitCredentials('acme', 'bob@kinet.local', 'correct-horse-battery');
    await screen.findByRole('heading', { name: /^two-factor authentication$/i });

    fireEvent.change(screen.getByLabelText(/verification code/i), { target: { value: '123456' } });
    fireEvent.click(screen.getByRole('button', { name: /verify & sign in/i }));

    await screen.findByRole('heading', { name: /^sign in$/i });
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/your verification session expired\. please sign in again\./i);
    expect((screen.getByLabelText(/tenant/i) as HTMLInputElement).value).toBe('acme');
    expect((screen.getByLabelText(/email/i) as HTMLInputElement).value).toBe('bob@kinet.local');
    expect((screen.getByLabelText(/^password$/i) as HTMLInputElement).value).toBe('');
  });

  it('Back button returns to password step preserving tenant and email', async () => {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login-options') {
        return jsonResponse({ tenant: null, signup: false });
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse({
          totp_required: true,
          mode: 'verify',
          expires_in: 300,
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <MemoryRouter initialEntries={['/login']}>
        <App />
      </MemoryRouter>,
    );

    await submitCredentials('acme', 'bob@kinet.local', 'correct-horse-battery');
    await screen.findByRole('heading', { name: /^two-factor authentication$/i });

    fireEvent.click(screen.getByRole('button', { name: /^back$/i }));

    await screen.findByRole('heading', { name: /^sign in$/i });
    expect((screen.getByLabelText(/tenant/i) as HTMLInputElement).value).toBe('acme');
    expect((screen.getByLabelText(/email/i) as HTMLInputElement).value).toBe('bob@kinet.local');
    expect((screen.getByLabelText(/^password$/i) as HTMLInputElement).value).toBe('');
  });
});
