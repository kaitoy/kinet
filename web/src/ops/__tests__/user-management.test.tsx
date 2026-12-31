import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession, getCurrentUser, setAccessToken } from '../../shared/api';
import type { ManagedUserRecord, Page } from '../../shared/types';
import { ReadOnlyProvider } from '../readOnly';
import {
  CreateUserDialog,
  EditUserDialog,
  ResetPasswordDialog,
  ResetTotpDialog,
  ToggleUserActiveDialog,
} from '../components/UserManagementDialogs';
import { UserManagementView } from '../components/UserManagementView';
import { jsonResponse } from '@/test-utils/apiResponse';
import { selectRadixOption } from '@/test-utils/radix';


function makeManagedUser(
  overrides: Partial<ManagedUserRecord> & { id: string; display_name: string; email: string },
): ManagedUserRecord {
  return {
    role: 'operator',
    is_active: true,
    avatar_style: 'emblem',
    totp_enabled: false,
    totp_enrolled: false,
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
      if (url === '/api/v1/tenant/settings') {
        return jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' });
      }
      requestedUrls.push(url);
      if (shouldFail) {
        shouldFail = false;
        return jsonResponse({ code: 'internal_error', message: 'Database unavailable' }, 500);
      }
      const list: Page<ManagedUserRecord> = {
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
      '2FA',
      'Created',
      'Updated',
      'Actions',
    ]);

    const rows = within(table).getAllByRole('row');
    expect(rows).toHaveLength(4); // 1 header + 3 users

    // Sticky-header separated table must paint 1px horizontal hairlines on body cells (td + row th).
    const tbody = table.querySelector('tbody')!;
    expect(table.className).toContain('border-separate');
    expect(tbody.className).toContain('[&_tr:not(:last-child)>td]:border-b');
    expect(tbody.className).toContain('[&_tr:not(:last-child)>th]:border-b');
    expect(tbody.className).toContain('[&_tr>*]:border-border');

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

      if (url.includes('q=name_or_email%3Alike%3Aslow')) {
        return new Promise<Response>((resolve) => {
          resolveSlow = resolve;
        });
      }
      if (url.includes('q=name_or_email%3Alike%3Afast')) {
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

    // Filter with q (top bar), plus Role and Status via column header menus, and sort by Email.
    const searchForm = screen.getByRole('search', { name: /filter users/i });
    fireEvent.change(within(searchForm).getByLabelText(/search/i), {
      target: { value: '  alice  ' },
    });

    // Role column header filter
    fireEvent.click(screen.getByTestId('data-table-header-role'));
    selectRadixOption('Filter Role', 'Operator');
    fireEvent.keyDown(window, { key: 'Escape' });

    // Status column header filter
    fireEvent.click(screen.getByTestId('data-table-header-is_active'));
    selectRadixOption('Filter Status', 'Inactive');
    fireEvent.keyDown(window, { key: 'Escape' });

    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=name_or_email%3Alike%3Aalice&q=role%3Aeq%3Aoperator&q=is_active%3Aeq%3Afalse&limit=25&offset=0',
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
        '/api/v1/users?q=name_or_email%3Alike%3Aalice&q=role%3Aeq%3Aoperator&q=is_active%3Aeq%3Afalse&limit=25&offset=25',
      );
    });
    expect(screen.getByText(/showing 26–26 of 30/i)).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /^previous$/i }));
    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=name_or_email%3Alike%3Aalice&q=role%3Aeq%3Aoperator&q=is_active%3Aeq%3Afalse&limit=25&offset=0',
      );
    });

    // Sort by Email ascending via column header menu
    fireEvent.click(screen.getByTestId('data-table-header-email'));
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=name_or_email%3Alike%3Aalice&q=role%3Aeq%3Aoperator&q=is_active%3Aeq%3Afalse&s=email&limit=25&offset=0',
      );
    });

    // Manually round-trip Role and Status back to empty sentinel without leaking __empty__.
    fireEvent.click(screen.getByTestId('data-table-header-role'));
    selectRadixOption('Filter Role', 'All roles');
    fireEvent.keyDown(window, { key: 'Escape' });

    fireEvent.click(screen.getByTestId('data-table-header-is_active'));
    selectRadixOption('Filter Status', 'All statuses');
    fireEvent.keyDown(window, { key: 'Escape' });

    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe(
        '/api/v1/users?q=name_or_email%3Alike%3Aalice&s=email&limit=25&offset=0',
      );
    });

    // Reset filters clears inputs, column filters, and sort, and fetches base query.
    fireEvent.click(within(searchForm).getByRole('button', { name: /reset filters/i }));
    await waitFor(() => {
      expect(seenRequests.at(-1)?.url).toBe('/api/v1/users?limit=25&offset=0');
    });
    expect((within(searchForm).getByLabelText(/search/i) as HTMLInputElement).value).toBe('');
    for (const req of seenRequests) {
      expect(req.url).not.toContain('__empty__');
    }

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
              code: 'conflict',
              message: 'Conflict',
              details: {
                conflicts: [
                  {
                    field: 'email',
                    server_value: body.email,
                    client_value: body.email,
                  },
                ],
              },
            },
            409,
          );
        }
        usersList = [newUser, ...usersList];
        return jsonResponse(newUser, 201);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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

    // Fix email, keep the short password -> password length error blocks POST.
    fireEvent.change(within(dialog).getByLabelText(/email/i), {
      target: { value: 'Diana@kinet.local' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /create user/i }));
    expect(within(dialog).getByText(/password must be at least 12 characters/i)).toBeTruthy();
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

    // Valid password -> first submit hits 409 conflict inline inside dialog.
    fireEvent.change(passwordInput, { target: { value: 'CorrectHorse1!' } });
    selectRadixOption(/^role$/i, 'Admin', dialog);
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
      avatar_style: 'emblem',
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
              code: 'conflict',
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
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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

    selectRadixOption(/^role$/i, 'Operator', dialog);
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
    selectRadixOption(/^role$/i, 'Requester', dialog);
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
    selectRadixOption(/^role$/i, 'Operator', dialog);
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
              code: 'conflict',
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
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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
    let dialog = screen.getByRole('alertdialog', { name: /deactivate user/i });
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
    dialog = screen.getByRole('alertdialog', { name: /activate user/i });
    fireEvent.click(within(dialog).getByRole('button', { name: /^activate user$/i }));
    banner = await screen.findByRole('status');
    expect(banner.textContent).toMatch(/activated.*carol requester/i);
    expect(patchCalls[1]).toEqual({
      url: `/api/v1/users/${inactiveRequester.id}`,
      body: { is_active: true },
    });

    // 3. Deactivate self -> 409 conflict inline first (keeping alertdialog open), then success triggers onSelfSessionRevoked.
    fireEvent.click(screen.getByRole('button', { name: /deactivate ada lovelace/i }));
    dialog = screen.getByRole('alertdialog', { name: /deactivate user/i });
    fireEvent.click(within(dialog).getByRole('button', { name: /^deactivate user$/i }));
    const alert = await within(dialog).findByRole('alert');
    expect(alert.textContent).toContain('Cannot deactivate or demote the last active admin user');
    expect(screen.getByRole('alertdialog', { name: /deactivate user/i })).toBeTruthy();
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
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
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

    fireEvent.change(within(dialog).getByLabelText(/^new password(\s*\*)?$/i), {
      target: { value: 'short' },
    });
    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'short' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));
    expect(within(dialog).getByText(/password must be at least 12 characters/i)).toBeTruthy();
    expect(resetCalls).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText(/^new password(\s*\*)?$/i), {
      target: { value: 'a'.repeat(1025) },
    });
    fireEvent.change(within(dialog).getByLabelText(/confirm password/i), {
      target: { value: 'a'.repeat(1025) },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset password$/i }));
    expect(within(dialog).getByText(/at most 1024 bytes/i)).toBeTruthy();
    expect(resetCalls).toHaveLength(0);

    fireEvent.change(within(dialog).getByLabelText(/^new password(\s*\*)?$/i), {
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

    fireEvent.change(within(dialog).getByLabelText(/^new password(\s*\*)?$/i), {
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

  it('retries failed pagination and search requests with lastRequestedOffset and clamps empty tail pages', async () => {
    const requestedUrls: string[] = [];
    let failOffset25Once = true;
    let failSearchOnce = true;
    let returnEmptyTailPage = false;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/tenant/settings') {
        return jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' });
      }
      if (url.startsWith('/api/v1/users/') && init?.method === 'PATCH') {
        returnEmptyTailPage = true;
        return jsonResponse({ ...inactiveRequester, is_active: false });
      }
      requestedUrls.push(url);

      if (url.includes('q=name_or_email%3Alike%3Abob')) {
        if (failSearchOnce) {
          failSearchOnce = false;
          return jsonResponse({ code: 'internal_error', message: 'Search timed out' }, 500);
        }
        return jsonResponse({ items: [operatorBob], total: 1, limit: 25, offset: 0 });
      }

      if (url.includes('offset=25')) {
        if (failOffset25Once) {
          failOffset25Once = false;
          return jsonResponse({ code: 'internal_error', message: 'Page 2 unavailable' }, 500);
        }
        if (returnEmptyTailPage) {
          return jsonResponse({ items: [], total: 25, limit: 25, offset: 25 });
        }
        return jsonResponse({
          items: [inactiveRequester],
          total: 26,
          limit: 25,
          offset: 25,
        });
      }

      return jsonResponse({
        items: [adminSelf, operatorBob],
        total: returnEmptyTailPage ? 25 : 26,
        limit: 25,
        offset: 0,
      });
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={vi.fn()}
      />,
    );

    await screen.findByText('Ada Lovelace');

    // 1. Click Next -> offset=25 fails -> Retry must request offset=25 (not stale offset=0).
    fireEvent.click(screen.getByRole('button', { name: /^next$/i }));
    const page2Alert = await screen.findByRole('alert');
    expect(page2Alert.textContent).toContain('Page 2 unavailable');

    fireEvent.click(within(page2Alert).getByRole('button', { name: /retry/i }));
    await screen.findByText('Carol Requester');
    expect(requestedUrls.slice(0, 3)).toEqual([
      '/api/v1/users?limit=25&offset=0',
      '/api/v1/users?limit=25&offset=25',
      '/api/v1/users?limit=25&offset=25',
    ]);
    expect(screen.getByText(/showing 26–26 of 26/i)).toBeTruthy();

    // 2. Mutation while on offset=25 shrinks total to 25 -> empty tail page auto-clamps to offset=0.
    fireEvent.click(screen.getByRole('button', { name: /activate carol requester/i }));
    const toggleDialog = screen.getByRole('alertdialog', { name: /activate user/i });
    fireEvent.click(within(toggleDialog).getByRole('button', { name: /^activate user$/i }));

    await screen.findByText('Ada Lovelace');
    expect(screen.getByText(/showing 1–2 of 25/i)).toBeTruthy();
    expect(screen.queryByText(/26–25/)).toBeNull();
    expect(requestedUrls.slice(3, 5)).toEqual([
      '/api/v1/users?limit=25&offset=25',
      '/api/v1/users?limit=25&offset=0',
    ]);

    // 3. Navigate back to offset=25, then submit search -> search fails -> Retry must use offset=0.
    returnEmptyTailPage = false;
    const searchForm = screen.getByRole('search', { name: /filter users/i });
    fireEvent.click(within(searchForm).getByRole('button', { name: /^search$/i }));
    await screen.findByText('Ada Lovelace');

    fireEvent.click(screen.getByRole('button', { name: /^next$/i }));
    await screen.findByText('Carol Requester');

    fireEvent.change(within(searchForm).getByLabelText(/search/i), { target: { value: 'bob' } });
    fireEvent.click(within(searchForm).getByRole('button', { name: /^search$/i }));

    const searchAlert = await screen.findByRole('alert');
    expect(searchAlert.textContent).toContain('Search timed out');
    fireEvent.click(within(searchAlert).getByRole('button', { name: /retry/i }));

    await screen.findByText('Bob Operator');
    expect(requestedUrls.slice(-2)).toEqual([
      '/api/v1/users?q=name_or_email%3Alike%3Abob&limit=25&offset=0',
      '/api/v1/users?q=name_or_email%3Alike%3Abob&limit=25&offset=0',
    ]);
  });

  it('disables Close and Cancel, blocks Escape/cancel while submitting, and ignores stale in-flight settlements', async () => {
    let resolveCreate!: (res: Response) => void;
    let rejectEdit!: (err: unknown) => void;
    let resolveToggle!: (res: Response) => void;
    let resolveReset!: (res: Response) => void;

    globalThis.fetch = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/users' && init?.method === 'POST') {
        return new Promise<Response>((resolve) => {
          resolveCreate = resolve;
        });
      }
      if (url === `/api/v1/users/${operatorBob.id}` && init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body));
        if ('is_active' in body) {
          return new Promise<Response>((resolve) => {
            resolveToggle = resolve;
          });
        }
        return new Promise<Response>((_, reject) => {
          rejectEdit = reject;
        });
      }
      if (url === `/api/v1/users/${operatorBob.id}/reset-password` && init?.method === 'POST') {
        return new Promise<Response>((resolve) => {
          resolveReset = resolve;
        });
      }
      return Promise.resolve(jsonResponse({ code: 'unexpected' }, 500));
    }) as typeof fetch;

    // 1. CreateUserDialog: Close/Cancel disabled, Escape + cancel event blocked, stale resolution ignored.
    const onCreateClose = vi.fn();
    const onCreated = vi.fn();
    const createView = render(
      <CreateUserDialog open={true} onClose={onCreateClose} onCreated={onCreated} />,
    );
    const createDialog = screen.getByRole('dialog', { name: /new user/i });
    fireEvent.change(within(createDialog).getByLabelText(/display name/i), {
      target: { value: 'New User' },
    });
    fireEvent.change(within(createDialog).getByLabelText(/email/i), {
      target: { value: 'new@kinet.local' },
    });
    fireEvent.change(within(createDialog).getByLabelText(/initial password/i), {
      target: { value: 'StrongPassword1!' },
    });
    fireEvent.click(within(createDialog).getByRole('button', { name: /create user/i }));

    expect(
      (within(createDialog).getByRole('button', { name: /^close$/i }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(createDialog).getByRole('button', { name: /^cancel$/i }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    fireEvent.keyDown(createDialog, { key: 'Escape' });
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onCreateClose).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog', { name: /new user/i })).toBeTruthy();

    // Parent closes dialog mid-flight, then stale POST resolves -> callbacks must NOT fire.
    createView.rerender(
      <CreateUserDialog open={false} onClose={onCreateClose} onCreated={onCreated} />,
    );
    resolveCreate(jsonResponse(operatorBob, 201));
    await Promise.resolve();
    await Promise.resolve();
    expect(onCreated).not.toHaveBeenCalled();
    expect(onCreateClose).not.toHaveBeenCalled();
    createView.unmount();

    // 2. EditUserDialog: Close/Cancel disabled, switching target user invalidates stale rejection.
    const onEditClose = vi.fn();
    const onUpdated = vi.fn();
    const editView = render(
      <EditUserDialog
        open={true}
        user={operatorBob}
        currentUserId={adminSelf.id}
        onClose={onEditClose}
        onUpdated={onUpdated}
      />,
    );
    const editDialog = screen.getByRole('dialog', { name: /edit user/i });
    fireEvent.change(within(editDialog).getByLabelText(/display name/i), {
      target: { value: 'Bob Renamed' },
    });
    fireEvent.click(within(editDialog).getByRole('button', { name: /save changes/i }));

    expect(
      (within(editDialog).getByRole('button', { name: /^close$/i }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(editDialog).getByRole('button', { name: /^cancel$/i }) as HTMLButtonElement).disabled,
    ).toBe(true);

    editView.rerender(
      <EditUserDialog
        open={true}
        user={inactiveRequester}
        currentUserId={adminSelf.id}
        onClose={onEditClose}
        onUpdated={onUpdated}
      />,
    );
    rejectEdit(new Error('Network dropped'));
    await Promise.resolve();
    await Promise.resolve();
    expect(onUpdated).not.toHaveBeenCalled();
    expect(onEditClose).not.toHaveBeenCalled();
    expect(within(screen.getByRole('dialog', { name: /edit user/i })).queryByRole('alert')).toBeNull();
    editView.unmount();

    // 3. ToggleUserActiveDialog: Cancel/Action disabled while submitting, does not auto-close, blocks Escape, stale resolution ignored after close.
    const onToggleClose = vi.fn();
    const onToggleUpdated = vi.fn();
    const toggleView = render(
      <ToggleUserActiveDialog
        open={true}
        user={operatorBob}
        currentUserId={adminSelf.id}
        onClose={onToggleClose}
        onUpdated={onToggleUpdated}
      />,
    );
    const toggleDialog = screen.getByRole('alertdialog', { name: /deactivate user/i });
    fireEvent.click(within(toggleDialog).getByRole('button', { name: /^deactivate user$/i }));

    expect(
      (within(toggleDialog).getByRole('button', { name: /^cancel$/i }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(
      (within(toggleDialog).getByRole('button', { name: /deactivating/i }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    fireEvent.keyDown(toggleDialog, { key: 'Escape' });
    expect(onToggleClose).not.toHaveBeenCalled();
    expect(screen.getByRole('alertdialog', { name: /deactivate user/i })).toBeTruthy();

    toggleView.rerender(
      <ToggleUserActiveDialog
        open={false}
        user={null}
        currentUserId={adminSelf.id}
        onClose={onToggleClose}
        onUpdated={onToggleUpdated}
      />,
    );
    resolveToggle(jsonResponse({ ...operatorBob, is_active: false }));
    await Promise.resolve();
    await Promise.resolve();
    expect(onToggleUpdated).not.toHaveBeenCalled();
    expect(onToggleClose).not.toHaveBeenCalled();
    toggleView.unmount();

    // 4. ResetPasswordDialog: Cancel/Close disabled while submitting, stale resolution ignored after close.
    const onResetClose = vi.fn();
    const onResetComplete = vi.fn();
    const resetView = render(
      <ResetPasswordDialog
        open={true}
        user={operatorBob}
        currentUserId={adminSelf.id}
        onClose={onResetClose}
        onResetComplete={onResetComplete}
      />,
    );
    const resetDialog = screen.getByRole('dialog', { name: /reset password/i });
    fireEvent.change(within(resetDialog).getByLabelText(/^new password(\s*\*)?$/i), {
      target: { value: 'ResetPassword1!' },
    });
    fireEvent.change(within(resetDialog).getByLabelText(/confirm password/i), {
      target: { value: 'ResetPassword1!' },
    });
    fireEvent.click(within(resetDialog).getByRole('button', { name: /^reset password$/i }));

    expect(
      (within(resetDialog).getByRole('button', { name: /^close$/i }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (within(resetDialog).getByRole('button', { name: /^cancel$/i }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    resetView.rerender(
      <ResetPasswordDialog
        open={false}
        user={null}
        currentUserId={adminSelf.id}
        onClose={onResetClose}
        onResetComplete={onResetComplete}
      />,
    );
    resolveReset(new Response(null, { status: 204 }));
    await Promise.resolve();
    await Promise.resolve();
    expect(onResetComplete).not.toHaveBeenCalled();
    expect(onResetClose).not.toHaveBeenCalled();
    resetView.unmount();

    // 5. ToggleUserActiveDialog: async failure keeps alertdialog open with inline role="alert", and idle Escape calls onClose once.
    let rejectToggle!: (err: unknown) => void;
    globalThis.fetch = vi.fn(
      () =>
        new Promise<Response>((_, reject) => {
          rejectToggle = reject;
        }),
    ) as typeof fetch;
    const onIdleToggleClose = vi.fn();
    const idleToggleView = render(
      <ToggleUserActiveDialog
        open={true}
        user={operatorBob}
        currentUserId={adminSelf.id}
        onClose={onIdleToggleClose}
        onUpdated={vi.fn()}
      />,
    );
    const activeToggleDialog = screen.getByRole('alertdialog', { name: /deactivate user/i });
    fireEvent.click(within(activeToggleDialog).getByRole('button', { name: /^deactivate user$/i }));
    rejectToggle(new Error('Request failed unexpectedly'));
    const toggleErrAlert = await within(activeToggleDialog).findByRole('alert');
    expect(toggleErrAlert.textContent).toContain('Request failed unexpectedly');
    expect(screen.getByRole('alertdialog', { name: /deactivate user/i })).toBeTruthy();
    expect(onIdleToggleClose).not.toHaveBeenCalled();

    fireEvent.keyDown(activeToggleDialog, { key: 'Escape' });
    expect(onIdleToggleClose).toHaveBeenCalledTimes(1);
    idleToggleView.unmount();
  });

  it('re-validates on blur when clearing an invalid input back to empty', () => {
    const createView = render(
      <CreateUserDialog open={true} onClose={vi.fn()} onCreated={vi.fn()} />,
    );
    const createDialog = screen.getByRole('dialog', { name: /new user/i });
    const passwordInput = within(createDialog).getByLabelText(/initial password/i);
    fireEvent.change(passwordInput, { target: { value: 'a'.repeat(1025) } });
    fireEvent.blur(passwordInput);
    expect(within(createDialog).getByText(/at most 1024 bytes/i)).toBeTruthy();

    fireEvent.change(passwordInput, { target: { value: '' } });
    fireEvent.blur(passwordInput);
    expect(within(createDialog).getByText(/password is required/i)).toBeTruthy();
    createView.unmount();

    const resetView = render(
      <ResetPasswordDialog
        open={true}
        user={operatorBob}
        currentUserId={adminSelf.id}
        onClose={vi.fn()}
        onResetComplete={vi.fn()}
      />,
    );
    const resetDialog = screen.getByRole('dialog', { name: /reset password/i });
    const newPwInput = within(resetDialog).getByLabelText(/^new password(\s*\*)?$/i);
    const confirmPwInput = within(resetDialog).getByLabelText(/confirm password/i);

    fireEvent.change(newPwInput, { target: { value: 'ValidPassword1!' } });
    fireEvent.change(confirmPwInput, { target: { value: 'wrong' } });
    fireEvent.blur(confirmPwInput);
    expect(within(resetDialog).getByText(/passwords do not match/i)).toBeTruthy();

    fireEvent.change(confirmPwInput, { target: { value: '' } });
    fireEvent.blur(confirmPwInput);
    expect(within(resetDialog).getByText(/please confirm the new password/i)).toBeTruthy();
    resetView.unmount();
  });

  it('delays UserManagementView Skeleton loading by 200ms without rendering progress element', async () => {
    vi.useFakeTimers();
    try {
      let resolveFetch!: (res: Response) => void;
      globalThis.fetch = vi.fn((input: RequestInfo | URL) => {
        const url = typeof input === 'string' ? input : input.toString();
        if (url === '/api/v1/tenant/settings') {
          return Promise.resolve(
            jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' }),
          );
        }
        return new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        });
      }) as typeof fetch;

      render(
        <UserManagementView
          currentUserId={adminSelf.id}
          onBackToActive={vi.fn()}
          onSelfSessionRevoked={vi.fn()}
        />,
      );

      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(document.querySelector('progress')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(199);
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(1);
      });
      const loadingRegion = screen.getByRole('status', { name: /loading users/i });
      expect(loadingRegion.getAttribute('aria-busy')).toBe('true');
      expect(document.querySelectorAll('[data-slot="skeleton"]').length).toBeGreaterThan(0);
      expect(document.querySelector('progress')).toBeNull();

      await act(async () => {
        resolveFetch(jsonResponse({ items: [adminSelf], total: 1, limit: 25, offset: 0 }));
        await Promise.resolve();
      });
      expect(document.querySelector('[data-slot="skeleton"]')).toBeNull();
      expect(screen.getByText('Ada Lovelace')).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it('renders 24px avatars in UserManagementView rows and supports Avatar Style preview and persistence in Create/Edit dialogs', async () => {
    const critterBob = makeManagedUser({
      id: '01950000-0000-7000-8000-000000000002',
      display_name: 'Bob Operator',
      email: 'bob@kinet.local',
      role: 'operator',
      avatar_style: 'critter',
    });

    applyAuthSession({
      access_token: 'admin-token',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: adminSelf.id,
        display_name: adminSelf.display_name,
        email: adminSelf.email,
        role: 'admin',
        is_active: true,
        avatar_style: 'emblem',
      },
    });

    const requests: Array<{ method: string; url: string; body?: unknown }> = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;
      requests.push({ method, url, body });

      if (url.startsWith('/api/v1/users') && method === 'GET') {
        return jsonResponse({ items: [adminSelf, critterBob], total: 2, limit: 25, offset: 0 });
      }
      if (url === '/api/v1/users' && method === 'POST') {
        return jsonResponse(
          makeManagedUser({
            id: '01950000-0000-7000-8000-000000000099',
            display_name: body.display_name,
            email: body.email,
            role: body.role,
            avatar_style: body.avatar_style ?? 'emblem',
          }),
          201,
        );
      }
      if (url === `/api/v1/users/${adminSelf.id}` && method === 'PATCH') {
        return jsonResponse({
          ...adminSelf,
          ...body,
        });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={vi.fn()}
      />,
    );

    await screen.findByText('Bob Operator');
    const bobRow = screen.getByText('Bob Operator').closest('tr')!;
    const bobAvatar = bobRow.querySelector('svg[data-avatar-variant="critter"][width="24"]');
    expect(bobAvatar).not.toBeNull();
    expect(bobAvatar?.parentElement?.className).toContain('w-full');
    expect(bobAvatar?.parentElement?.className).toContain('min-w-0');
    expect(screen.getByText('Bob Operator').className).toContain('truncate');

    // CreateUserDialog: pick Kinetic Critter and verify 36px preview + POST payload
    fireEvent.click(screen.getByRole('button', { name: /new user/i }));
    const createDialog = await screen.findByRole('dialog', { name: /new user/i });
    expect(createDialog.querySelector('svg[data-avatar-variant="emblem"][width="36"]')).not.toBeNull();
    selectRadixOption(/avatar style/i, 'Kinetic Critter', createDialog);
    expect(createDialog.querySelector('svg[data-avatar-variant="critter"][width="36"]')).not.toBeNull();

    fireEvent.change(within(createDialog).getByLabelText(/display name/i), {
      target: { value: 'New Critter' },
    });
    fireEvent.change(within(createDialog).getByLabelText(/^email/i), {
      target: { value: 'new-critter@kinet.local' },
    });
    fireEvent.change(within(createDialog).getByLabelText(/initial password/i), {
      target: { value: 'StrongPass123!' },
    });
    fireEvent.click(within(createDialog).getByRole('button', { name: /create user/i }));

    await waitFor(() => {
      expect(requests).toContainEqual(
        expect.objectContaining({
          method: 'POST',
          url: '/api/v1/users',
          body: expect.objectContaining({ avatar_style: 'critter' }),
        }),
      );
    });

    // EditUserDialog on self: switch to Kinetic Critter -> PATCH + updates in-memory currentUser
    fireEvent.click(screen.getByRole('button', { name: `Edit ${adminSelf.display_name}` }));
    const editDialog = await screen.findByRole('dialog', { name: /edit user/i });
    expect(editDialog.querySelector('svg[data-avatar-variant="emblem"][width="36"]')).not.toBeNull();
    selectRadixOption(/avatar style/i, 'Kinetic Critter', editDialog);
    expect(editDialog.querySelector('svg[data-avatar-variant="critter"][width="36"]')).not.toBeNull();

    fireEvent.click(within(editDialog).getByRole('button', { name: /save changes/i }));

    await waitFor(() => {
      expect(requests).toContainEqual(
        expect.objectContaining({
          method: 'PATCH',
          url: `/api/v1/users/${adminSelf.id}`,
          body: { avatar_style: 'critter' },
        }),
      );
    });
    expect(getCurrentUser()?.avatar_style).toBe('critter');
  });

  it('renders 2FA badges, filters/sorts by totp_enrolled, and toggles totp_enabled in EditUserDialog', async () => {
    const enrolledAdmin = makeManagedUser({
      ...adminSelf,
      totp_enabled: true,
      totp_enrolled: true,
    });
    const pendingBob = makeManagedUser({
      ...operatorBob,
      totp_enabled: true,
      totp_enrolled: false,
    });
    const offCarol = makeManagedUser({
      ...inactiveRequester,
      is_active: true,
      totp_enabled: false,
      totp_enrolled: false,
    });

    applyAuthSession({
      access_token: 'admin-token',
      token_type: 'Bearer',
      expires_in: 900,
      attachments: { enabled: false, max_bytes: 0, part_bytes: 0, single_upload_max_bytes: 0 },
      user: {
        id: enrolledAdmin.id,
        display_name: enrolledAdmin.display_name,
        email: enrolledAdmin.email,
        role: 'admin',
        is_active: true,
        avatar_style: 'emblem',
        totp_enabled: true,
        totp_enrolled: true,
      },
    });

    const userUrls: string[] = [];
    const patchCalls: Array<{ url: string; body: Record<string, unknown> }> = [];
    let usersList: ManagedUserRecord[] = [enrolledAdmin, pendingBob, offCarol];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      const method = init?.method ?? 'GET';
      if (url === '/api/v1/tenant/settings') {
        return jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' });
      }
      if (url.startsWith('/api/v1/users') && method === 'GET') {
        userUrls.push(url);
        return jsonResponse({ items: usersList, total: usersList.length, limit: 25, offset: 0 });
      }
      if (url.startsWith('/api/v1/users/') && method === 'PATCH') {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        patchCalls.push({ url, body });
        const target = usersList.find((u) => url.endsWith(`/${u.id}`))!;
        const updated: ManagedUserRecord = {
          ...target,
          ...body,
          totp_enrolled: body.totp_enabled === false ? false : target.totp_enrolled,
        };
        usersList = usersList.map((u) => (u.id === updated.id ? updated : u));
        return jsonResponse(updated);
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const onSelfSessionRevoked = vi.fn();
    render(
      <UserManagementView
        currentUserId={enrolledAdmin.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={onSelfSessionRevoked}
      />,
    );

    await screen.findByText('Ada Lovelace');

    const adaRow = screen.getByText('Ada Lovelace').closest('tr')!;
    const bobRow = screen.getByText('Bob Operator').closest('tr')!;
    const carolRow = screen.getByText('Carol Requester').closest('tr')!;

    expect(within(adaRow).getByText('2FA')).toBeTruthy();
    expect(within(bobRow).getByText('Pending')).toBeTruthy();
    expect(within(carolRow).getByText('Off')).toBeTruthy();

    // Reset 2FA button only renders for enrolled users
    expect(within(adaRow).getByRole('button', { name: /reset 2fa for ada lovelace/i })).toBeTruthy();
    expect(within(bobRow).queryByRole('button', { name: /reset 2fa/i })).toBeNull();
    expect(within(carolRow).queryByRole('button', { name: /reset 2fa/i })).toBeNull();

    // Filter and sort on the 2FA column
    fireEvent.click(screen.getByTestId('data-table-header-totp_enrolled'));
    selectRadixOption('Filter 2FA', 'Enrolled');
    fireEvent.click(screen.getByRole('button', { name: 'Sort ascending' }));
    await waitFor(() => {
      expect(userUrls.at(-1)).toBe(
        '/api/v1/users?q=totp_enrolled%3Aeq%3Atrue&s=totp_enrolled&limit=25&offset=0',
      );
    });
    fireEvent.keyDown(window, { key: 'Escape' });

    // Edit Carol (unenrolled, off) -> enable 2FA
    fireEvent.click(screen.getByRole('button', { name: /edit carol requester/i }));
    let dialog = screen.getByRole('dialog', { name: /edit user/i });
    const carolSwitch = within(dialog).getByRole('switch', { name: /two-factor authentication/i });
    expect(carolSwitch.getAttribute('aria-checked')).toBe('false');
    expect(
      within(dialog).getByText(/set up an authenticator app at their next sign-in/i),
    ).toBeTruthy();
    fireEvent.click(carolSwitch);
    fireEvent.click(within(dialog).getByRole('button', { name: /save changes/i }));

    await waitFor(() => {
      expect(patchCalls[0]).toEqual({
        url: `/api/v1/users/${offCarol.id}`,
        body: { totp_enabled: true },
      });
    });

    // Edit self (Ada, enrolled) -> disable 2FA syncs updateCurrentUser without revoking session
    fireEvent.click(screen.getByRole('button', { name: /edit ada lovelace/i }));
    dialog = screen.getByRole('dialog', { name: /edit user/i });
    const adaSwitch = within(dialog).getByRole('switch', { name: /two-factor authentication/i });
    expect(adaSwitch.getAttribute('aria-checked')).toBe('true');
    expect(
      within(dialog).getByText(/clears the authenticator and invalidates remembered devices/i),
    ).toBeTruthy();
    fireEvent.click(adaSwitch);
    fireEvent.click(within(dialog).getByRole('button', { name: /save changes/i }));

    await waitFor(() => {
      expect(patchCalls[1]).toEqual({
        url: `/api/v1/users/${enrolledAdmin.id}`,
        body: { totp_enabled: false },
      });
    });
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();
    expect(getCurrentUser()?.totp_enabled).toBe(false);
    expect(getCurrentUser()?.totp_enrolled).toBe(false);
  });

  it('locks totp_enabled on and shows Pending for unenrolled users when tenant enforces MFA', async () => {
    const offBob = makeManagedUser({
      ...operatorBob,
      totp_enabled: false,
      totp_enrolled: false,
    });
    const patchCalls: Array<Record<string, unknown>> = [];

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/tenant/settings') {
        return jsonResponse({ require_mfa: true, updated_at: '2026-12-31T00:00:00Z' });
      }
      if (url.startsWith('/api/v1/users') && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ items: [offBob], total: 1, limit: 25, offset: 0 });
      }
      if (url.startsWith('/api/v1/users/') && init?.method === 'PATCH') {
        patchCalls.push(JSON.parse(String(init.body)) as Record<string, unknown>);
        return jsonResponse({ ...offBob, ...patchCalls.at(-1) });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    render(
      <UserManagementView
        currentUserId={adminSelf.id}
        onBackToActive={vi.fn()}
        onSelfSessionRevoked={vi.fn()}
      />,
    );

    await screen.findByText('Bob Operator');
    const bobRow = screen.getByText('Bob Operator').closest('tr')!;
    await waitFor(() => {
      expect(within(bobRow).getByText('Pending')).toBeTruthy();
    });

    fireEvent.click(screen.getByRole('button', { name: /edit bob operator/i }));
    const dialog = screen.getByRole('dialog', { name: /edit user/i });
    const mfaSwitch = within(dialog).getByRole('switch', {
      name: /two-factor authentication/i,
    }) as HTMLButtonElement;
    expect(mfaSwitch.getAttribute('aria-checked')).toBe('true');
    expect(mfaSwitch.disabled).toBe(true);
    expect(
      within(dialog).getByText(
        'Required by tenant security policy. To recover a lost authenticator app, use Reset 2FA.',
      ),
    ).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText(/display name/i), {
      target: { value: 'Bob Updated' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: /save changes/i }));

    await waitFor(() => {
      expect(patchCalls).toEqual([{ display_name: 'Bob Updated' }]);
    });
  });

  it('resets 2FA via ResetTotpDialog, handles errors inline, hides Reset 2FA in read-only mode, and invokes onSelfSessionRevoked for self', async () => {
    const enrolledSelf = makeManagedUser({
      ...adminSelf,
      totp_enabled: true,
      totp_enrolled: true,
    });
    const enrolledBob = makeManagedUser({
      ...operatorBob,
      totp_enabled: true,
      totp_enrolled: true,
    });

    const resetCalls: string[] = [];
    let failOnce = true;

    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/tenant/settings') {
        return jsonResponse({ require_mfa: false, updated_at: '2026-12-31T00:00:00Z' });
      }
      if (url.startsWith('/api/v1/users') && (!init?.method || init.method === 'GET')) {
        return jsonResponse({
          items: [enrolledSelf, enrolledBob],
          total: 2,
          limit: 25,
          offset: 0,
        });
      }
      if (url.endsWith('/reset-totp') && init?.method === 'POST') {
        resetCalls.push(url);
        if (failOnce) {
          failOnce = false;
          return jsonResponse({ code: 'internal_error', message: 'Reset failed' }, 500);
        }
        const target = url.includes(enrolledSelf.id) ? enrolledSelf : enrolledBob;
        return jsonResponse({ ...target, totp_enrolled: false });
      }
      return jsonResponse({ code: 'not_found', message: 'Not found' }, 404);
    }) as typeof fetch;

    const onSelfSessionRevoked = vi.fn();
    const { rerender } = render(
      <ReadOnlyProvider value={true}>
        <UserManagementView
          currentUserId={enrolledSelf.id}
          onBackToActive={vi.fn()}
          onSelfSessionRevoked={onSelfSessionRevoked}
        />
      </ReadOnlyProvider>,
    );

    await screen.findByText('Bob Operator');
    expect(screen.queryByRole('button', { name: /reset 2fa/i })).toBeNull();

    rerender(
      <ReadOnlyProvider value={false}>
        <UserManagementView
          currentUserId={enrolledSelf.id}
          onBackToActive={vi.fn()}
          onSelfSessionRevoked={onSelfSessionRevoked}
        />
      </ReadOnlyProvider>,
    );

    // 1. Reset Bob's 2FA -> inline error first, then succeeds with status banner
    fireEvent.click(await screen.findByRole('button', { name: /reset 2fa for bob operator/i }));
    let dialog = screen.getByRole('alertdialog', { name: /reset 2fa for bob operator\?/i });
    expect(dialog.textContent).toMatch(/all active sessions will be signed out immediately/i);
    expect(dialog.textContent).not.toMatch(/this is your own account/i);

    fireEvent.click(within(dialog).getByRole('button', { name: /^reset 2fa$/i }));
    const errAlert = await within(dialog).findByRole('alert');
    expect(errAlert.textContent).toContain('Reset failed');
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole('button', { name: /^reset 2fa$/i }));
    const banner = await screen.findByRole('status');
    expect(banner.textContent).toContain(
      'Reset 2FA for Bob Operator (bob@kinet.local). Active sessions have been revoked.',
    );
    expect(resetCalls.slice(0, 2)).toEqual([
      `/api/v1/users/${enrolledBob.id}/reset-totp`,
      `/api/v1/users/${enrolledBob.id}/reset-totp`,
    ]);
    expect(onSelfSessionRevoked).not.toHaveBeenCalled();

    // 2. Reset own 2FA -> displays self warning and calls onSelfSessionRevoked
    fireEvent.click(screen.getByRole('button', { name: /reset 2fa for ada lovelace/i }));
    dialog = screen.getByRole('alertdialog', { name: /reset 2fa for ada lovelace\?/i });
    expect(dialog.textContent).toMatch(/this is your own account — you will be signed out immediately/i);

    fireEvent.click(within(dialog).getByRole('button', { name: /^reset 2fa$/i }));
    await waitFor(() => {
      expect(onSelfSessionRevoked).toHaveBeenCalledTimes(1);
    });
    expect(resetCalls.at(-1)).toBe(`/api/v1/users/${enrolledSelf.id}/reset-totp`);
  });

  it('keeps ResetTotpDialog open and ignores stale settlement after close', async () => {
    const enrolledBob = makeManagedUser({
      ...operatorBob,
      totp_enabled: true,
      totp_enrolled: true,
    });
    let resolveReset!: (res: Response) => void;
    globalThis.fetch = vi.fn(
      () =>
        new Promise<Response>((resolve) => {
          resolveReset = resolve;
        }),
    ) as typeof fetch;

    const onClose = vi.fn();
    const onResetComplete = vi.fn();
    const { rerender } = render(
      <ResetTotpDialog
        open={true}
        user={enrolledBob}
        currentUserId={adminSelf.id}
        onClose={onClose}
        onResetComplete={onResetComplete}
      />,
    );

    const dialog = screen.getByRole('alertdialog', { name: /reset 2fa for bob operator\?/i });
    fireEvent.click(within(dialog).getByRole('button', { name: /^reset 2fa$/i }));
    expect(
      (within(dialog).getByRole('button', { name: /^cancel$/i }) as HTMLButtonElement).disabled,
    ).toBe(true);
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(onClose).not.toHaveBeenCalled();

    rerender(
      <ResetTotpDialog
        open={false}
        user={null}
        currentUserId={adminSelf.id}
        onClose={onClose}
        onResetComplete={onResetComplete}
      />,
    );
    resolveReset(jsonResponse({ ...enrolledBob, totp_enrolled: false }));
    await Promise.resolve();
    await Promise.resolve();
    expect(onResetComplete).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });
});
