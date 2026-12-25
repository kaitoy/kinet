import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthProvider } from '@/auth/AuthContext';
import {
  applyAuthSession,
  clearAuthSession,
  getCurrentUser,
} from '@/shared/api';
import { clearAvatarCache } from '@/shared/avatarCache';
import { jsonResponse } from '@/test-utils/apiResponse';
import { MAX_AVATAR_UPLOAD_BYTES, ProfileView } from '../ProfileView';

const ATTACHMENTS = {
  enabled: false,
  max_bytes: 0,
  part_bytes: 0,
  single_upload_max_bytes: 0,
};

describe('ProfileView', () => {
  const originalFetch = globalThis.fetch;
  const originalCreateObjectURL = URL.createObjectURL;
  const originalRevokeObjectURL = URL.revokeObjectURL;

  beforeEach(() => {
    clearAuthSession();
    clearAvatarCache();
    URL.createObjectURL = vi.fn(() => 'blob:mock-avatar-preview');
    URL.revokeObjectURL = vi.fn();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    clearAvatarCache();
    globalThis.fetch = originalFetch;
    URL.createObjectURL = originalCreateObjectURL;
    URL.revokeObjectURL = originalRevokeObjectURL;
    vi.restoreAllMocks();
  });

  function seedUser(overrides?: { avatar_style?: 'emblem' | 'critter'; avatar_updated_at?: string | null }) {
    const user = {
      id: '01950000-0000-7000-8000-000000000010',
      display_name: 'Aoi Sato',
      email: 'aoi@kinet.local',
      role: 'operator' as const,
      is_active: true,
      avatar_style: overrides?.avatar_style ?? ('emblem' as const),
      avatar_updated_at: overrides?.avatar_updated_at ?? null,
    };
    applyAuthSession({
      access_token: 'token-a',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: ATTACHMENTS,
      user,
    });
    return user;
  }

  it('displays account details, switches generated avatar style via PATCH /api/v1/auth/me, and updates document.title', async () => {
    const user = seedUser();
    document.title = 'Operator Workbench | kinet';

    const patchBodies: unknown[] = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'token-a',
          token_type: 'Bearer',
          expires_in: 900,
          attachments: ATTACHMENTS,
          user,
        });
      }
      if (url === '/api/v1/auth/me' && init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body));
        patchBodies.push(body);
        return jsonResponse({
          ...user,
          avatar_style: body.avatar_style,
        });
      }
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const onBack = vi.fn();
    const { unmount } = render(
      <AuthProvider>
        <ProfileView workspaceKey="ops" backLabel="Back to Active Queue" onBack={onBack} />
      </AuthProvider>,
    );

    expect(await screen.findByRole('heading', { name: /^Profile$/i })).toBeTruthy();
    expect(document.title).toBe('Profile | kinet');
    expect(screen.getAllByText('Aoi Sato').length).toBeGreaterThan(0);
    expect(screen.getAllByText('aoi@kinet.local').length).toBeGreaterThan(0);

    const emblemRadio = screen.getByRole('radio', { name: /Kinet Emblem/i }) as HTMLInputElement;
    const critterRadio = screen.getByRole('radio', { name: /Kinetic Critter/i }) as HTMLInputElement;
    expect(emblemRadio.checked).toBe(true);
    expect(critterRadio.checked).toBe(false);

    fireEvent.click(critterRadio);

    await waitFor(() => {
      expect(patchBodies).toEqual([{ avatar_style: 'critter' }]);
    });
    await waitFor(() => {
      expect(critterRadio.checked).toBe(true);
    });
    expect(getCurrentUser()?.avatar_style).toBe('critter');
    expect(screen.getByRole('status').textContent).toContain('Kinetic Critter');

    fireEvent.click(screen.getByRole('button', { name: /Back to Active Queue/i }));
    expect(onBack).toHaveBeenCalledTimes(1);

    unmount();
    expect(document.title).toBe('Operator Workbench | kinet');
  });

  it('previews, validates, uploads, and removes a custom avatar image', async () => {
    const user = seedUser();
    const uploadedTimestamp = '2026-12-23T12:00:00Z';

    let uploadCalled = false;
    let deleteCalled = false;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/refresh') {
        return jsonResponse({
          access_token: 'token-a',
          token_type: 'Bearer',
          expires_in: 900,
          attachments: ATTACHMENTS,
          user,
        });
      }
      if (url === '/api/v1/auth/me/avatar' && init?.method === 'PUT') {
        uploadCalled = true;
        expect(init.body).toBeInstanceOf(FormData);
        return jsonResponse({
          ...user,
          avatar_updated_at: uploadedTimestamp,
        });
      }
      if (url === '/api/v1/auth/me/avatar' && init?.method === 'DELETE') {
        deleteCalled = true;
        return jsonResponse({
          ...user,
          avatar_updated_at: null,
        });
      }
      if (url === `/api/v1/users/${user.id}/avatar`) {
        return new Response(new Uint8Array([0x89, 0x50, 0x4e, 0x47]), {
          status: 200,
          headers: { 'Content-Type': 'image/png' },
        });
      }
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <AuthProvider>
        <ProfileView workspaceKey="portal" backLabel="Back to My Tickets" onBack={vi.fn()} />
      </AuthProvider>,
    );

    const fileInput = (await screen.findByLabelText(/Choose avatar image/i)) as HTMLInputElement;

    // Oversized file is rejected client-side before upload
    const oversized = new File([new Uint8Array(MAX_AVATAR_UPLOAD_BYTES + 1)], 'huge.png', {
      type: 'image/png',
    });
    fireEvent.change(fileInput, { target: { files: [oversized] } });
    expect((await screen.findByRole('alert')).textContent).toContain('2 MiB');

    // Unsupported MIME type rejected client-side
    const svgFile = new File(['<svg></svg>'], 'bad.svg', { type: 'image/svg+xml' });
    fireEvent.change(fileInput, { target: { files: [svgFile] } });
    expect((await screen.findByRole('alert')).textContent).toContain('Unsupported image format');

    // Valid PNG shows preview and Upload button
    const validPng = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])], 'me.png', {
      type: 'image/png',
    });
    fireEvent.change(fileInput, { target: { files: [validPng] } });

    expect(screen.getByText(/me\.png/i)).toBeTruthy();
    const uploadBtn = screen.getByRole('button', { name: /Upload Image/i });
    fireEvent.click(uploadBtn);

    await waitFor(() => {
      expect(uploadCalled).toBe(true);
    });
    await waitFor(() => {
      expect(getCurrentUser()?.avatar_updated_at).toBe(uploadedTimestamp);
    });
    expect(screen.getByRole('status').textContent).toContain('Profile image updated');

    // Remove Image button is now shown and calls DELETE /api/v1/auth/me/avatar
    const removeBtn = await screen.findByRole('button', { name: /Remove Image/i });
    fireEvent.click(removeBtn);

    await waitFor(() => {
      expect(deleteCalled).toBe(true);
    });
    await waitFor(() => {
      expect(getCurrentUser()?.avatar_updated_at).toBeNull();
    });
    expect(screen.queryByRole('button', { name: /Remove Image/i })).toBeNull();
  });

  it('ignores a stale PATCH /api/v1/auth/me response when the session changes in flight', async () => {
    const user = seedUser();

    let resolvePatch!: (response: Response) => void;
    const patchDeferred = new Promise<Response>((resolve) => {
      resolvePatch = resolve;
    });
    let bodyRead!: () => void;
    const bodyReadPromise = new Promise<void>((resolve) => {
      bodyRead = resolve;
    });

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/auth/me' && init?.method === 'PATCH') {
        return patchDeferred;
      }
      if (url === '/api/v1/notifications/preferences') {
        return jsonResponse({ email_delivery_enabled: true, items: [] });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <AuthProvider>
        <ProfileView workspaceKey="ops" backLabel="Back" onBack={vi.fn()} />
      </AuthProvider>,
    );

    const critterRadio = await screen.findByRole('radio', { name: /Kinetic Critter/i });
    fireEvent.click(critterRadio);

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
        avatar_updated_at: null,
      },
    });

    const staleResponse = jsonResponse({
      ...user,
      avatar_style: 'critter',
    });
    const originalText = staleResponse.text.bind(staleResponse);
    staleResponse.text = async () => {
      const text = await originalText();
      bodyRead();
      return text;
    };
    resolvePatch(staleResponse);

    await bodyReadPromise;
    await new Promise((resolve) => setTimeout(resolve, 20));

    expect(getCurrentUser()?.id).toBe('01950000-0000-7000-8000-000000000020');
    expect(getCurrentUser()?.avatar_style).toBe('emblem');
  });
});
