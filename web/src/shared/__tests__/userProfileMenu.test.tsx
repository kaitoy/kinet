import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthProvider } from '@/auth/AuthContext';
import {
  applyAuthSession,
  clearAuthSession,
  getCurrentUser,
} from '@/shared/api';
import { jsonResponse } from '@/test-utils/apiResponse';
import { UserProfileMenu } from '../UserProfileMenu';

const ATTACHMENTS = {
  enabled: false,
  max_bytes: 0,
  part_bytes: 0,
  single_upload_max_bytes: 0,
};

function openRadixDropdown(trigger: HTMLElement) {
  fireEvent.keyDown(trigger, { key: 'Enter' });
}

describe('UserProfileMenu and AuthContext.updateAvatarStyle', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    clearAuthSession();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
  });

  it('renders the signed-in user avatar + name and updates avatar_style via PATCH /api/v1/auth/me', async () => {
    applyAuthSession({
      access_token: 'token-a',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'Aoi Sato',
        email: 'aoi@kinet.local',
        role: 'operator',
        is_active: true,
        avatar_style: 'emblem',
      },
    });

    const patchBodies: unknown[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'token-a',
          token_type: 'Bearer',
          expires_in: 900,
          attachments: ATTACHMENTS,
          user: {
            id: '01950000-0000-7000-8000-000000000010',
            display_name: 'Aoi Sato',
            email: 'aoi@kinet.local',
            role: 'operator',
            is_active: true,
            avatar_style: 'emblem',
          },
        });
      }
      if (url === '/api/v1/auth/me' && init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body));
        patchBodies.push(body);
        return jsonResponse({
          id: '01950000-0000-7000-8000-000000000010',
          display_name: 'Aoi Sato',
          email: 'aoi@kinet.local',
          role: 'operator',
          is_active: true,
          avatar_style: body.avatar_style,
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <AuthProvider>
        <UserProfileMenu />
      </AuthProvider>,
    );

    const trigger = await screen.findByRole('button', {
      name: /Aoi Sato \(aoi@kinet\.local\)/i,
    });
    expect(trigger.querySelector('svg[data-avatar-variant="emblem"]')).not.toBeNull();

    openRadixDropdown(trigger);

    const emblemOption = await screen.findByRole('menuitemradio', { name: /Kinet Emblem/i });
    const critterOption = screen.getByRole('menuitemradio', { name: /Kinetic Critter/i });
    expect(emblemOption.querySelector('svg[width="24"]')).not.toBeNull();
    expect(critterOption.querySelector('svg[width="24"]')).not.toBeNull();

    fireEvent.click(critterOption);

    await waitFor(() => {
      expect(patchBodies).toEqual([{ avatar_style: 'critter' }]);
    });
    await waitFor(() => {
      expect(trigger.querySelector('svg[data-avatar-variant="critter"]')).not.toBeNull();
    });
    expect(getCurrentUser()?.avatar_style).toBe('critter');
  });

  it('keeps the dropdown open and displays role="alert" when PATCH /api/v1/auth/me fails', async () => {
    applyAuthSession({
      access_token: 'token-err',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user: {
        id: '01950000-0000-7000-8000-000000000011',
        display_name: 'Aoi Sato',
        email: 'aoi@kinet.local',
        role: 'operator',
        is_active: true,
        avatar_style: 'emblem',
      },
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/me' && init?.method === 'PATCH') {
        return jsonResponse({ code: 'internal_error', message: 'Failed to save avatar style' }, 500);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <AuthProvider>
        <UserProfileMenu />
      </AuthProvider>,
    );

    const trigger = await screen.findByRole('button', {
      name: /Aoi Sato \(aoi@kinet\.local\)/i,
    });
    openRadixDropdown(trigger);
    fireEvent.click(await screen.findByRole('menuitemradio', { name: /Kinetic Critter/i }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Failed to save avatar style');
    expect(getCurrentUser()?.avatar_style).toBe('emblem');
  });

  it('ignores a stale PATCH /api/v1/auth/me response if session switches or clears in flight (Review Focus #4)', async () => {
    applyAuthSession({
      access_token: 'token-a',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'User A',
        email: 'a@kinet.local',
        role: 'operator',
        is_active: true,
        avatar_style: 'emblem',
      },
    });

    let resolvePatch!: (response: Response) => void;
    const patchDeferred = new Promise<Response>((resolve) => {
      resolvePatch = resolve;
    });
    let responseBodyRead!: () => void;
    const bodyReadPromise = new Promise<void>((resolve) => {
      responseBodyRead = resolve;
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/me' && init?.method === 'PATCH') {
        return patchDeferred;
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <AuthProvider>
        <UserProfileMenu />
      </AuthProvider>,
    );

    const trigger = await screen.findByRole('button', { name: /User A \(a@kinet\.local\)/i });
    openRadixDropdown(trigger);
    fireEvent.click(await screen.findByRole('menuitemradio', { name: /Kinetic Critter/i }));

    // User A signs out and User B signs in while User A's PATCH is still pending.
    clearAuthSession();
    applyAuthSession({
      access_token: 'token-b',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user: {
        id: '01950000-0000-7000-8000-000000000020',
        display_name: 'User B',
        email: 'b@kinet.local',
        role: 'requester',
        is_active: true,
        avatar_style: 'emblem',
      },
    });

    const staleResponse = jsonResponse({
      id: '01950000-0000-7000-8000-000000000010',
      display_name: 'User A',
      email: 'a@kinet.local',
      role: 'operator',
      is_active: true,
      avatar_style: 'critter',
    });
    const originalText = staleResponse.text.bind(staleResponse);
    staleResponse.text = async () => {
      const text = await originalText();
      responseBodyRead();
      return text;
    };
    resolvePatch(staleResponse);

    // Wait until apiFetch has parsed the stale PATCH response and settled its continuations.
    await bodyReadPromise;
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(getCurrentUser()?.id).toBe('01950000-0000-7000-8000-000000000020');
    expect(getCurrentUser()?.avatar_style).toBe('emblem');
  });

  it('ignores a stale PATCH /api/v1/auth/me response when the user signs out while it is in flight (Review Focus #4)', async () => {
    applyAuthSession({
      access_token: 'token-a',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user: {
        id: '01950000-0000-7000-8000-000000000010',
        display_name: 'User A',
        email: 'a@kinet.local',
        role: 'operator',
        is_active: true,
        avatar_style: 'emblem',
      },
    });

    let resolvePatch!: (response: Response) => void;
    const patchDeferred = new Promise<Response>((resolve) => {
      resolvePatch = resolve;
    });
    let responseBodyRead!: () => void;
    const bodyReadPromise = new Promise<void>((resolve) => {
      responseBodyRead = resolve;
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/me' && init?.method === 'PATCH') {
        return patchDeferred;
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <AuthProvider>
        <UserProfileMenu />
      </AuthProvider>,
    );

    const trigger = await screen.findByRole('button', { name: /User A \(a@kinet\.local\)/i });
    openRadixDropdown(trigger);
    fireEvent.click(await screen.findByRole('menuitemradio', { name: /Kinetic Critter/i }));

    clearAuthSession();

    const staleResponse = jsonResponse({
      id: '01950000-0000-7000-8000-000000000010',
      display_name: 'User A',
      email: 'a@kinet.local',
      role: 'operator',
      is_active: true,
      avatar_style: 'critter',
    });
    const originalText = staleResponse.text.bind(staleResponse);
    staleResponse.text = async () => {
      const text = await originalText();
      responseBodyRead();
      return text;
    };
    resolvePatch(staleResponse);

    await bodyReadPromise;
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(getCurrentUser()).toBeNull();
  });
});
