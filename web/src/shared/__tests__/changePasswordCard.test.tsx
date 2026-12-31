import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthProvider } from '@/auth/AuthContext';
import {
  applyAuthSession,
  clearAuthSession,
  getAuthSession,
  getSessionEpoch,
} from '@/shared/api';
import type { AuthSessionResponse } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { ProfileView } from '../ProfileView';

const SESSION: AuthSessionResponse = {
  access_token: 'token-a',
  token_type: 'Bearer',
  expires_in: 900,
  attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
  user: {
    id: '01950000-0000-7000-8000-000000000010',
    display_name: 'Aoi Sato',
    email: 'aoi@kinet.local',
    role: 'operator',
    is_active: true,
    avatar_style: 'emblem',
    avatar_updated_at: null,
  },
};

describe('ChangePasswordCard', () => {
  const originalFetch = globalThis.fetch;
  const changes: { body: unknown; authorization: string | null }[] = [];
  let changeResponse: () => Response;
  let refreshResponse: (() => Response) | null;

  function renderProfile(session: AuthSessionResponse = SESSION) {
    applyAuthSession(session);
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === '/api/v1/auth/refresh') {
        return refreshResponse ? refreshResponse() : jsonResponse(session);
      }
      if (url === '/api/v1/auth/me' && (!init?.method || init.method === 'GET')) {
        return jsonResponse(session.user);
      }
      if (url === '/api/v1/auth/me/password') {
        changes.push({
          body: JSON.parse(String(init?.body)),
          authorization: new Headers(init?.headers).get('Authorization'),
        });
        return changeResponse();
      }
      return jsonResponse({ email_delivery_enabled: true, items: [] });
    }) as typeof fetch;
    render(
      <AuthProvider>
        <ProfileView workspaceKey="portal" backLabel="Back" onBack={() => undefined} />
      </AuthProvider>,
    );
  }

  function getPasswordCard(): HTMLElement {
    const heading = screen.getByRole('heading', { name: /^Password$/i });
    const card = heading.closest('[data-slot="card"]');
    if (!card) {
      throw new Error('Password card not found');
    }
    return card as HTMLElement;
  }

  function submit(current: string, next: string, confirm: string) {
    const card = within(getPasswordCard());
    fireEvent.change(card.getByLabelText(/^Current password/), { target: { value: current } });
    fireEvent.change(card.getByLabelText(/^New password/), { target: { value: next } });
    fireEvent.change(card.getByLabelText(/^Confirm new password/), { target: { value: confirm } });
    fireEvent.click(card.getByRole('button', { name: 'Change password' }));
  }

  beforeEach(() => {
    clearAuthSession();
    changes.length = 0;
    refreshResponse = null;
    changeResponse = () => jsonResponse({ ...SESSION, access_token: 'token-b' });
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  it('validates the fields before sending anything', () => {
    renderProfile();
    submit('', 'short', 'other');
    const card = within(getPasswordCard());
    expect(card.getByText('Enter your current password.')).toBeTruthy();
    expect(card.getByText('Password must be at least 12 characters.')).toBeTruthy();
    expect(card.getByText('Passwords do not match.')).toBeTruthy();
    expect(document.activeElement).toBe(card.getByLabelText(/^Current password/));
    expect(changes).toEqual([]);
  });

  it('switches to the returned session without a session change and clears the fields', async () => {
    renderProfile();
    const epoch = getSessionEpoch();
    submit('old-password', 'new-password', 'new-password');

    const card = within(getPasswordCard());
    expect(
      await card.findByText('Password changed. Other sessions were signed out.'),
    ).toBeTruthy();
    expect(changes).toEqual([
      {
        body: { current_password: 'old-password', new_password: 'new-password' },
        authorization: 'Bearer token-a',
      },
    ]);
    expect(getAuthSession()?.access_token).toBe('token-b');
    expect(getSessionEpoch()).toBe(epoch);
    expect((card.getByLabelText(/^Current password/) as HTMLInputElement).value).toBe('');
  });

  it('shows a rejected current password and stays signed in', async () => {
    changeResponse = () =>
      jsonResponse({ code: 'validation_error', message: 'current password is incorrect' }, 400);
    renderProfile();
    submit('wrong-password', 'new-password', 'new-password');

    expect(await screen.findByText('current password is incorrect')).toBeTruthy();
    expect(changes).toHaveLength(1);
    expect(getAuthSession()?.access_token).toBe('token-a');
  });

  it('refreshes a rejected access token and retries, even if the role changed', async () => {
    renderProfile();
    const promoted = {
      ...SESSION,
      access_token: 'token-b',
      user: { ...SESSION.user, role: 'admin' as const },
    };
    changeResponse = () =>
      changes.length === 1
        ? jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401)
        : jsonResponse({ ...promoted, access_token: 'token-c' });
    refreshResponse = () => jsonResponse(promoted);
    submit('old-password', 'new-password', 'new-password');

    await waitFor(() => expect(getAuthSession()?.access_token).toBe('token-c'));
    expect(changes.map((change) => change.authorization)).toEqual([
      'Bearer token-a',
      'Bearer token-b',
    ]);
  });

  it('does not retry as a different user', async () => {
    renderProfile();
    changeResponse = () => jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
    refreshResponse = () =>
      jsonResponse({ ...SESSION, access_token: 'token-x', user: { ...SESSION.user, id: 'other' } });
    submit('old-password', 'new-password', 'new-password');

    await waitFor(() => expect(getAuthSession()?.access_token).toBe('token-x'));
    expect(changes).toHaveLength(1);
  });

  it('signs out when the refresh is rejected too', async () => {
    renderProfile();
    changeResponse = () => jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
    refreshResponse = changeResponse;
    submit('old-password', 'new-password', 'new-password');

    await waitFor(() => expect(getAuthSession()).toBeNull());
    expect(changes).toHaveLength(1);
  });

  it('is hidden while impersonating', async () => {
    renderProfile({ ...SESSION, impersonated_by: { id: 'root', display_name: 'Root' } });
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Profile' })).toBeTruthy());
    expect(screen.queryByRole('heading', { name: 'Password' })).toBeNull();
  });
});
