import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from '@/App';
import { applyAuthSession, clearAuthSession } from '@/shared/api';
import type { AuthSessionResponse, UserRole } from '@/shared/types';
import { jsonResponse } from '@/test-utils/apiResponse';
import { AuthProvider } from '../AuthContext';
import OAuthAuthorizePage from '../OAuthAuthorizePage';

const SEARCH = '?response_type=code&client_id=https%3A%2F%2Fclaude.ai%2Fc&state=a%26b';

function sessionOf(role: UserRole): AuthSessionResponse {
  return {
    access_token: 'token',
    token_type: 'Bearer',
    expires_in: 900,
    attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
    user: {
      id: '01950000-0000-7000-8000-000000000010',
      display_name: 'Aoi Sato',
      email: 'aoi@kinet.local',
      role,
      is_active: true,
      avatar_style: 'emblem',
      avatar_updated_at: null,
    },
    tenant:
      role === 'super_admin'
        ? null
        : { id: '01950000-0000-7000-8000-000000000001', slug: 'acme', display_name: 'Acme' },
  };
}

describe('OAuthAuthorizePage', () => {
  const originalFetch = globalThis.fetch;
  const leave = vi.fn();
  let previews: string[];
  let decisions: unknown[];
  let previewResponse: () => Response;

  function mockApi(session: AuthSessionResponse | null) {
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === '/api/v1/auth/refresh') {
        return session
          ? jsonResponse(session)
          : jsonResponse({ code: 'unauthorized', message: 'Unauthorized' }, 401);
      }
      if (url === '/api/v1/auth/login') {
        return jsonResponse(sessionOf('requester'));
      }
      if (url.startsWith('/api/v1/oauth/authorization')) {
        if (init?.method === 'POST') {
          decisions.push(JSON.parse(String(init.body)));
          return jsonResponse({ redirect_to: 'https://claude.ai/back?code=1' });
        }
        previews.push(url);
        return previewResponse();
      }
      return jsonResponse({ tenant: null, signup: false });
    }) as typeof fetch;
  }

  function renderPage(session: AuthSessionResponse) {
    applyAuthSession(session);
    mockApi(session);
    render(
      <MemoryRouter initialEntries={[`/oauth/authorize${SEARCH}`]}>
        <AuthProvider>
          <OAuthAuthorizePage leave={leave} />
        </AuthProvider>
      </MemoryRouter>,
    );
  }

  beforeEach(() => {
    clearAuthSession();
    leave.mockReset();
    previews = [];
    decisions = [];
    previewResponse = () =>
      jsonResponse({
        client_name: 'Claude',
        client_host: 'claude.ai',
        redirect_host: 'claude.ai',
        redirect_is_local: false,
      });
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
  });

  it.each([
    ['Allow', true],
    ['Deny', false],
  ])('sends the request with the decision and leaves on %s', async (label, approve) => {
    renderPage(sessionOf('operator'));
    await screen.findByRole('heading', { name: 'Connect Claude?' });
    expect(screen.getByText('Aoi Sato (aoi@kinet.local)')).toBeTruthy();
    expect(screen.getByText('Acme')).toBeTruthy();
    expect(screen.getByText(/If you are given a higher role later/)).toBeTruthy();
    expect(previews[0]).toBe(`/api/v1/oauth/authorization${SEARCH}`);

    fireEvent.click(screen.getByRole('button', { name: label }));
    await waitFor(() => expect(leave).toHaveBeenCalledWith('https://claude.ai/back?code=1'));
    expect(decisions).toEqual([
      {
        request: { response_type: 'code', client_id: 'https://claude.ai/c', state: 'a&b' },
        approve,
      },
    ]);
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Allow' }).disabled).toBe(true);
  });

  it('offers no decision on a request that the server rejects', async () => {
    previewResponse = () =>
      jsonResponse({ code: 'validation_error', message: 'redirect_uri is not registered' }, 400);
    renderPage(sessionOf('operator'));
    await screen.findByText('redirect_uri is not registered');
    expect(screen.queryByRole('button', { name: 'Allow' })).toBeNull();
  });

  it('turns away super admins and impersonated sessions without asking the server', async () => {
    renderPage(sessionOf('super_admin'));
    await screen.findByRole('heading', { name: 'This account cannot connect apps' });
    cleanup();
    renderPage({
      ...sessionOf('operator'),
      impersonated_by: { id: '01950000-0000-7000-8000-000000000099', display_name: 'Root' },
    });
    await screen.findByText('Apps cannot be connected while you act as another user.');
    expect(previews).toEqual([]);
  });

  it('returns to the consent page after signing in', async () => {
    mockApi(null);
    render(
      <MemoryRouter initialEntries={[`/oauth/authorize${SEARCH}`]}>
        <App />
      </MemoryRouter>,
    );
    fireEvent.change(await screen.findByLabelText('Email'), {
      target: { value: 'aoi@kinet.local' },
    });
    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'secret-password' } });
    fireEvent.click(screen.getByRole('button', { name: 'Sign In' }));
    await screen.findByRole('heading', { name: 'Connect Claude?' });
    expect(previews[0]).toBe(`/api/v1/oauth/authorization${SEARCH}`);
  });
});
