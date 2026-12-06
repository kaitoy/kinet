import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '../../shared/api';
import type { ManagedUserRecord, UserListResponse } from '../../shared/types';
import { UserManagementView } from '../components/UserManagementView';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

function makeManagedUser(
  overrides: Partial<ManagedUserRecord> & { id: string; display_name: string; email: string },
): ManagedUserRecord {
  return {
    role: 'operator',
    is_active: true,
    created_at: '2026-12-01T09:00:00Z',
    updated_at: '2026-12-05T12:30:00Z',
    ...overrides,
  };
}

describe('UserManagementView and accessible dialogs', () => {
  const originalFetch = globalThis.fetch;

  const adminSelf = makeManagedUser({
    id: '01950000-0000-7000-8000-000000000001',
    display_name: 'Ada Lovelace',
    email: 'ada@kinet.local',
    role: 'admin',
    is_active: true,
    created_at: '2026-12-01T08:00:00Z',
    updated_at: '2026-12-06T08:00:00Z',
  });

  const operatorBob = makeManagedUser({
    id: '01950000-0000-7000-8000-000000000002',
    display_name: 'Bob Operator',
    email: 'bob@kinet.local',
    role: 'operator',
    is_active: true,
    created_at: '2026-12-02T10:00:00Z',
    updated_at: '2026-12-05T11:00:00Z',
  });

  const inactiveRequester = makeManagedUser({
    id: '01950000-0000-7000-8000-000000000003',
    display_name: 'Carol Requester',
    email: 'carol@example.com',
    role: 'requester',
    is_active: false,
    created_at: '2026-12-03T14:00:00Z',
    updated_at: '2026-12-04T15:00:00Z',
  });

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

  it('loads GET /api/v1/users?limit=25&offset=0 and renders table columns, (You) marker, badges, timestamps, and error retry', async () => {
    const requestedUrls: string[] = [];
    let shouldFail = true;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      requestedUrls.push(url);
      if (shouldFail) {
        shouldFail = false;
        return jsonResponse({ error: 'internal_error', message: 'Database unavailable' }, 500);
      }
      const list: UserListResponse = {
        items: [adminSelf, operatorBob, inactiveRequester],
        total: 3,
        limit: 25,
        offset: 0,
      };
      return jsonResponse(list);
    }) as typeof fetch;

    const onBackToActive = vi.fn();
    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={onBackToActive}
        onSelfSessionRevoked={vi.fn()}
      />,
    );

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Database unavailable');
    fireEvent.click(within(alert).getByRole('button', { name: /retry/i }));

    const table = await screen.findByRole('table', { name: /user accounts/i });
    expect(requestedUrls).toEqual([
      '/api/v1/users?limit=25&offset=0',
      '/api/v1/users?limit=25&offset=0',
    ]);

    const columnHeaders = within(table).getAllByRole('columnheader');
    expect(columnHeaders.map((h) => h.textContent?.trim())).toEqual([
      'Display Name',
      'Email',
      'Role',
      'Status',
      'Created',
      'Updated',
      'Actions',
    ]);

    const rows = within(table).getAllByRole('row');
    expect(rows).toHaveLength(4); // 1 header + 3 users

    // Row 1: current admin has (You) badge, Admin role badge, Active status badge, ISO time elements.
    const adminRow = rows[1];
    expect(within(adminRow).getByText('Ada Lovelace')).toBeTruthy();
    expect(within(adminRow).getByText('(You)')).toBeTruthy();
    expect(within(adminRow).getByText('ada@kinet.local')).toBeTruthy();
    expect(within(adminRow).getByText('Admin')).toBeTruthy();
    expect(within(adminRow).getByText('Active')).toBeTruthy();
    const times = adminRow.querySelectorAll('time');
    expect(times).toHaveLength(2);
    expect(times[0].getAttribute('dateTime')).toBe(adminSelf.created_at);
    expect(times[1].getAttribute('dateTime')).toBe(adminSelf.updated_at);

    // Row 3: inactive requester shows Requester and Inactive text badges.
    const carolRow = rows[3];
    expect(within(carolRow).getByText('Carol Requester')).toBeTruthy();
    expect(within(carolRow).queryByText('(You)')).toBeNull();
    expect(within(carolRow).getByText('Requester')).toBeTruthy();
    expect(within(carolRow).getByText('Inactive')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /back to tickets/i }));
    expect(onBackToActive).toHaveBeenCalledTimes(1);
  });

  it('issues exact search, role, status, reset, and pagination query params and ignores stale out-of-order responses', async () => {
    const seenRequests: Array<{ url: string; signal?: AbortSignal | null }> = [];
    let resolveSlow!: (res: Response) => void;

    globalThis.fetch = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      seenRequests.push({ url, signal: init?.signal });

      if (url.includes('q=slow')) {
        return new Promise<Response>((resolve) => {
          resolveSlow = resolve;
        });
      }
      if (url.includes('q=fast')) {
        return Promise.resolve(
          jsonResponse({
            items: [operatorBob],
            total: 1,
            limit: 25,
            offset: 0,
          }),
        );
      }
      if (url.includes('offset=25')) {
        return Promise.resolve(
          jsonResponse({
            items: [inactiveRequester],
            total: 30,
            limit: 25,
            offset: 25,
          }),
        );
      }
      return Promise.resolve(
        jsonResponse({
          items: [adminSelf, operatorBob],
          total: 30,
          limit: 25,
          offset: 0,
        }),
      );
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={vi.fn()}
      />,
    );

    await screen.findByText('Ada Lovelace');
    expect(screen.getByText(/showing 1–2 of 30/i)).toBeTruthy();

    // Filter with q, role, and is_active.
    const searchForm = screen.getByRole('search', { name: /filter users/i });
    fireEvent.change(within(searchForm).getByLabelText(/search/i), {
      target: { value: '  alice  ' },
    });
    fireEvent.change(within(searchForm).getByLabelText(/^role$/i), {
      target: { value: 'operator' },
    });
    fireEvent.change(within(searchForm).getByLabelText(/^status$/i), {
      target: { value: 'false' },
    });
    fireEvent.click(within(searchForm).getByRole('button', { name: /^search$/i }));

    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=alice&role=operator&is_active=false&limit=25&offset=0',
      );
    });

    // Pagination Next and Previous preserve submitted filters.
    const nextBtn = screen.getByRole('button', { name: /^next$/i });
    const prevBtn = screen.getByRole('button', { name: /^previous$/i });
    expect((prevBtn as HTMLButtonElement).disabled).toBe(true);
    expect((nextBtn as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(nextBtn);
    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=alice&role=operator&is_active=false&limit=25&offset=25',
      );
    });
    expect(screen.getByText(/showing 26–26 of 30/i)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /^previous$/i }));
    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=alice&role=operator&is_active=false&limit=25&offset=0',
      );
    });

    // Reset filters clears inputs and fetches base query.
    fireEvent.click(within(searchForm).getByRole('button', { name: /reset filters/i }));
    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe('/api/v1/users?limit=25&offset=0');
    });
    expect((within(searchForm).getByLabelText(/search/i) as HTMLInputElement).value).toBe('');
    expect((within(searchForm).getByLabelText(/^role$/i) as HTMLSelectElement).value).toBe('');
    expect((within(searchForm).getByLabelText(/^status$/i) as HTMLSelectElement).value).toBe('');

    // Out-of-order responses: start slow request then submit fast request before slow resolves.
    fireEvent.change(within(searchForm).getByLabelText(/search/i), {
      target: { value: 'slow' },
    });
    fireEvent.click(within(searchForm).getByRole('button', { name: /^search$/i }));
    const slowReq = seenRequests.at(-1)!;

    fireEvent.change(within(searchForm).getByLabelText(/search/i), {
      target: { value: 'fast' },
    });
    fireEvent.click(within(searchForm).getByRole('button', { name: /^search$/i }));

    await screen.findByText('Bob Operator');
    expect(screen.queryByText('Ada Lovelace')).toBeNull();
    expect(slowReq.signal?.aborted).toBe(true);

    // Late resolution of stale slow request must be ignored.
    resolveSlow(
      jsonResponse({
        items: [inactiveRequester],
        total: 1,
        limit: 25,
        offset: 0,
      }),
    );

    await waitFor(() => {
      expect(screen.getByText('Bob Operator')).toBeTruthy();
      expect(screen.queryByText('Carol Requester')).toBeNull();
    });
  });

  it('validates Create User client-side, toggles password visibility, handles 409 email conflict, creates user, and shows dismissible status banner', async () => {
    const newUser = makeManagedUser({
      id: '01950000-0000-7000-8000-000000000099',
      display_name: 'Diana Prince',
      email: 'diana@kinet.local',
      role: 'admin',
      is_active: true,
    });
    let usersList: ManagedUserRecord[] = [adminSelf];
    let rejectDuplicate = true;
    const postPayloads: unknown[] = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/users') && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ items: usersList, total: usersList.length, limit: 25, offset: 0 });
      }
      if (url === '/api/v1/users' && init?.method === 'POST') {
        const body = JSON.parse(String(init.body));
        postPayloads.push(body);
        if (rejectDuplicate) {
          rejectDuplicate = false;
          return jsonResponse(
            {
              error: 'conflict',
              message: 'Conflict',
              conflicts: [
                {
                  field: 'email',
                  server_value: body.email,
                  client_value: body.email,
                },
              ],
            },
            409,
          );
        }
        usersList = [newUser, ...usersList];
        return jsonResponse(newUser, 201);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={vi.fn()}
      />,
    );

    await screen.findByText('Ada Lovelace');
    fireEvent.click(screen.getByRole('button', { name: /new user/i }));

    const dialog = screen.getByRole('dialog', { name: /new user/i });

    // Submit empty -> client-side validation blocks POST.
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));
    expect(within(dialog).getByText(/display name is required/i)).toBeTruthy();
    expect(postPayloads).toHaveLength(0);

    // Fill invalid email and short password -> blocked client-side.
    fireEvent.change(within(dialog).getByLabelText(/display name/i), {
      target: { value: '  Diana Prince  ' },
    });
    fireEvent.change(within(dialog).getByLabelText(/email/i), {
      target: { value: 'not-an-email' },
    });
    const passwordInput = within(dialog).getByLabelText(/initial password/i) as HTMLInputElement;
    fireEvent.change(passwordInput, { target: { value: 'short7' } });
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));
    expect(within(dialog).getByText(/valid email address/i)).toBeTruthy();
    expect(postPayloads).toHaveLength(0);

    // Fix email, keep 7-char password -> password length error blocks POST.
    fireEvent.change(within(dialog).getByLabelText(/email/i), {
      target: { value: 'Diana@kinet.local' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));
    expect(within(dialog).getByText(/password must be at least 8 characters/i)).toBeTruthy();
    expect(passwordInput.getAttribute('aria-invalid')).toBe('true');
    expect(postPayloads).toHaveLength(0);

    // Oversized > 1024-byte password -> blocked client-side.
    fireEvent.change(passwordInput, { target: { value: 'a'.repeat(1025) } });
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));
    expect(within(dialog).getByText(/at most 1024 bytes/i)).toBeTruthy();
    expect(postPayloads).toHaveLength(0);

    // Password show/hide toggle.
    const toggleBtn = within(dialog).getByRole('button', { name: /show password/i });
    expect(passwordInput.type).toBe('password');
    expect(toggleBtn.getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(toggleBtn);
    expect(passwordInput.type).toBe('text');
    expect(
      within(dialog).getByRole('button', { name: /hide password/i }).getAttribute('aria-pressed'),
    ).toBe('true');

    // Valid password > 7 chars -> first submit hits 409 conflict inline inside dialog.
    fireEvent.change(passwordInput, { target: { value: 'CorrectHorse1!' } });
    fireEvent.change(within(dialog).getByLabelText(/^role$/i), { target: { value: 'admin' } });
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));

    const conflictAlert = await within(dialog).findByRole('alert');
    expect(conflictAlert.textContent).toMatch(/email.*already exists/i);
    expect(screen.getByRole('dialog', { name: /new user/i })).toBeTruthy();

    // Retry submit -> succeeds (201), closes dialog, refreshes table, and shows dismissible status banner.
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));

    const statusBanner = await screen.findByRole('status');
    expect(statusBanner.getAttribute('aria-live')).toBe('polite');
    expect(statusBanner.textContent).toContain('Diana Prince');
    expect(screen.queryByRole('dialog', { name: /new user/i })).toBeNull();
    expect(await screen.findByText('Diana Prince')).toBeTruthy();
    expect(postPayloads[1]).toEqual({
      display_name: 'Diana Prince',
      email: 'diana@kinet.local',
      role: 'admin',
      password: 'CorrectHorse1!',
    });

    fireEvent.click(within(statusBanner).getByRole('button', { name: /dismiss/i }));
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('edits users via EditUserDialog, shows role-downgrade warning and 409 last-admin conflict inline, and signs out on self-demotion', async () => {
    const onSelfSessionRevoked = vi.fn();
    let usersList: ManagedUserRecord[] = [adminSelf, operatorBob];
    let failLastAdmin = true;
    const patchRequests: Array<{ url: string; body: unknown }> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/users') && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ items: usersList, total: usersList.length, limit: 25, offset: 0 });
      }
      if (url.startsWith('/api/v1/users/') && init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body));
        patchRequests.push({ url, body });
        if (failLastAdmin) {
          failLastAdmin = false;
          return jsonResponse(
            {
              error: 'conflict',
              message: 'Cannot deactivate or demote the last active admin user',
            },
            409,
          );
        }
        if (url.endsWith(`/${operatorBob.id}`)) {
          const updated: ManagedUserRecord = {
            ...operatorBob,
            ...body,
            updated_at: '2026-12-06T12:00:00Z',
          };
          usersList = [adminSelf, updated];
          return jsonResponse(updated);
        }
        if (url.endsWith(`/${adminSelf.id}`)) {
          const updated: ManagedUserRecord = {
            ...adminSelf,
            ...body,
            updated_at: '2026-12-06T12:05:00Z',
          };
          return jsonResponse(updated);
        }
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={onSelfSessionRevoked}
      />,
    );

    await screen.findByText('Bob Operator');

    // 1. Attempt demoting self -> shows role-downgrade warning and surfaces 409 last-admin error inline.
    fireEvent.click(screen.getByRole('button', { name: /edit ada lovelace/i }));
    let dialog = screen.getByRole('dialog', { name: /edit user/i });
    expect(within(dialog).queryByText(/revoke.*session/i)).toBeNull();

    fireEvent.change(within(dialog).getByLabelText(/^role$/i), {
      target: { value: 'operator' },
    });
    expect(within(dialog).getByText(/immediately revoke your active sessions/i)).toBeTruthy();

    fireEvent.click(within(dialog).getByRole('button', { name: /save changes/i }));
    const conflictAlert = await within(dialog).findByRole('alert');
    expect(conflictAlert.textContent).toContain('Cannot deactivate or demote the last active admin user');
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole('button', { name: /cancel/i }));

    // 2. Edit Bob Operator (display_name and downgrade to requester) -> succeeds and shows status banner.
    fireEvent.click(screen.getByRole('button', { name: /edit bob operator/i }));
    dialog = screen.getByRole('dialog', { name: /edit user/i });
    fireEvent.change(within(dialog).getByLabelText(/display name/i), {
      target: { value: 'Bob Requester' },
    });
    fireEvent.change(within(dialog).getByLabelText(/^role$/i), {
      target: { value: 'requester' },
    });
    expect(within(dialog).getByText(/immediately revoke their active sessions/i)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole('button', { name: /save changes/i }));

    const banner = await screen.findByRole('status');
    expect(banner.textContent).toContain('Bob Requester');
    expect(await screen.findByText('Bob Requester')).toBeTruthy();
    expect(patchRequests[1]).toEqual({
      url: `/api/v1/users/${operatorBob.id}`,
      body: { display_name: 'Bob Requester', role: 'requester' },
    });
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();

    // 3. Self-demotion succeeding -> invokes onSelfSessionRevoked immediately.
    fireEvent.click(screen.getByRole('button', { name: /edit ada lovelace/i }));
    dialog = screen.getByRole('dialog', { name: /edit user/i });
    fireEvent.change(within(dialog).getByLabelText(/^role$/i), {
      target: { value: 'operator' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /save changes/i }));

    await waitFor(() => {
      expect(onSelfSessionRevoked).toHaveBeenCalledTimes(1);
    });
  });

  it('confirms Activate/Deactivate in ToggleUserActiveDialog, shows 409 inline, and invokes onSelfSessionRevoked when deactivating self', async () => {
    const onSelfSessionRevoked = vi.fn();
    let usersList: ManagedUserRecord[] = [adminSelf, operatorBob, inactiveRequester];
    let failSelfDeactivate = true;
    const patchCalls: Array<{ url: string; body: unknown }> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/users') && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ items: usersList, total: usersList.length, limit: 25, offset: 0 });
      }
      if (url.startsWith('/api/v1/users/') && init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body));
        patchCalls.push({ url, body });
        if (url.endsWith(`/${adminSelf.id}`) && failSelfDeactivate) {
          failSelfDeactivate = false;
          return jsonResponse(
            {
              error: 'conflict',
              message: 'Cannot deactivate or demote the last active admin user',
            },
            409,
          );
        }
        const target = usersList.find((u) => url.endsWith(`/${u.id}`))!;
        const updated: ManagedUserRecord = {
          ...target,
          is_active: Boolean(body.is_active),
          updated_at: '2026-12-06T12:15:00Z',
        };
        usersList = usersList.map((u) => (u.id === updated.id ? updated : u));
        return jsonResponse(updated);
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={onSelfSessionRevoked}
      />,
    );

    await screen.findByText('Bob Operator');

    // 1. Deactivate Bob -> sends { is_active: false }, refreshes list, shows status banner.
    fireEvent.click(screen.getByRole('button', { name: /deactivate bob operator/i }));
    let dialog = screen.getByRole('dialog', { name: /deactivate user/i });
    expect(dialog.textContent).toContain('Bob Operator');
    expect(dialog.textContent).toContain('bob@kinet.local');
    expect(dialog.textContent).toMatch(/blocks sign-in.*revokes all active sessions/i);

    fireEvent.click(within(dialog).getByRole('button', { name: /^deactivate user$/i }));
    let banner = await screen.findByRole('status');
    expect(banner.textContent).toMatch(/deactivated.*bob operator/i);
    expect(patchCalls[0]).toEqual({
      url: `/api/v1/users/${operatorBob.id}`,
      body: { is_active: false },
    });

    // 2. Activate Carol -> sends { is_active: true }, refreshes list, shows status banner.
    fireEvent.click(screen.getByRole('button', { name: /activate carol requester/i }));
    dialog = screen.getByRole('dialog', { name: /activate user/i });
    fireEvent.click(within(dialog).getByRole('button', { name: /^activate user$/i }));
    banner = await screen.findByRole('status');
    expect(banner.textContent).toMatch(/activated.*carol requester/i);
    expect(patchCalls[1]).toEqual({
      url: `/api/v1/users/${inactiveRequester.id}`,
      body: { is_active: true },
    });

    // 3. Deactivate self -> 409 conflict inline first, then success triggers onSelfSessionRevoked.
    fireEvent.click(screen.getByRole('button', { name: /deactivate ada lovelace/i }));
    dialog = screen.getByRole('dialog', { name: /deactivate user/i });
    fireEvent.click(within(dialog).getByRole('button', { name: /^deactivate user$/i }));
    const alert = await within(dialog).findByRole('alert');
    expect(alert.textContent).toContain('Cannot deactivate or demote the last active admin user');
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole('button', { name: /^deactivate user$/i }));
    await waitFor(() => {
      expect(onSelfSessionRevoked).toHaveBeenCalledTimes(1);
    });
  });

  it('validates ResetPasswordDialog client-side, submits reset-password, shows banner, and triggers onSelfSessionRevoked on self reset', async () => {
    const onSelfSessionRevoked = vi.fn();
    const resetCalls: Array<{ url: string; body: unknown }> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url.startsWith('/api/v1/users') && (!init?.method || init.method === 'GET')) {
        return jsonResponse({
          items: [adminSelf, operatorBob],
          total: 2,
          limit: 25,
          offset: 0,
        });
      }
      if (url.endsWith('/reset-password') && init?.method === 'POST') {
        resetCalls.push({ url, body: JSON.parse(String(init.body)) });
        return new Response(null, { status: 204 });
      }
      return jsonResponse({ error: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={onSelfSessionRevoked}
      />,
    );

    await screen.findByText('Bob Operator');

    // 1. Reset Bob's password with client-side validation checks.
    fireEvent.click(screen.getByRole('button', { name: /reset password for bob operator/i }));
    let dialog = screen.getByRole('dialog', { name: /reset password/i });

    fireEvent.change(within(dialog).getByLabelText(/^new password$/i), {
      target: { value: 'short' },
    });
    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'short' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));
    expect(within(dialog).getByText(/password must be at least 8 characters/i)).toBeTruthy();
    expect(resetCalls).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText(/^new password$/i), {
      target: { value: 'a'.repeat(1025) },
    });
    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'a'.repeat(1025) },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));
    expect(within(dialog).getByText(/at most 1024 bytes/i)).toBeTruthy();
    expect(resetCalls).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText(/^new password$/i), {
      target: { value: 'ValidPassword1!' },
    });
    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'DifferentPass2!' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));
    expect(within(dialog).getByText(/passwords do not match/i)).toBeTruthy();
    expect(resetCalls).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'ValidPassword1!' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));

    const banner = await screen.findByRole('status');
    expect(banner.textContent).toContain('Bob Operator');
    expect(resetCalls[0]).toEqual({
      url: `/api/v1/users/${operatorBob.id}/reset-password`,
      body: { password: 'ValidPassword1!' },
    });
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();

    // 2. Reset own password -> invokes onSelfSessionRevoked immediately.
    fireEvent.click(screen.getByRole('button', { name: /reset password for ada lovelace/i }));
    dialog = screen.getByRole('dialog', { name: /reset password/i });
    expect(dialog.textContent).toMatch(/immediately sign you out/i);

    fireEvent.change(within(dialog).getByLabelText(/^new password$/i), {
      target: { value: 'NewAdminPass99!' },
    });
    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'NewAdminPass99!' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));

    await waitFor(() => {
      expect(onSelfSessionRevoked).toHaveBeenCalledTimes(1);
    });
  });
});
