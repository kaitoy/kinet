import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { applyAuthSession, clearAuthSession } from '@/shared/api';
import { jsonResponse } from '@/test-utils/apiResponse';
import type { NotificationListResponse, NotificationRecord } from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { buildNotificationsQuery } from '../api';
import {
  computeNextPollDelayMs,
  formatNotificationRelativeTime,
  formatNotificationTypeLabel,
  NOTIFICATION_POLL_BASE_MS,
  NOTIFICATION_POLL_JITTER_MS,
} from '../format';
import {
  NotificationsProvider,
  useNotifications,
  type NotificationsContextValue,
} from '../NotificationsContext';

function makeNotification(overrides: Partial<NotificationRecord> = {}): NotificationRecord {
  return {
    id: '01950000-0000-7000-8000-00000000n001',
    ticket_id: '01950000-0000-7000-8000-000000000101',
    path: '/ops/tickets/01950000-0000-7000-8000-000000000101',
    actor_id: '01950000-0000-7000-8000-000000000010',
    notification_type: 'ticket_assigned',
    title: 'Assigned to INC-000001',
    body: 'Database connection pool exhausted',
    payload: {
      ticket_key: 'INC-000001',
      ticket_type: 'incident',
      ticket_title: 'Database connection pool exhausted',
    },
    read: false,
    created_at: '2026-12-21T15:00:00Z',
    ...overrides,
  };
}

function makeListResponse(
  items: NotificationRecord[],
  unreadCount = items.filter((item) => !item.read).length,
): NotificationListResponse {
  return {
    items,
    total: items.length,
    unread_count: unreadCount,
    limit: 50,
    offset: 0,
  };
}

function setVisibilityState(state: DocumentVisibilityState): void {
  Object.defineProperty(document, 'visibilityState', {
    configurable: true,
    value: state,
  });
  document.dispatchEvent(new Event('visibilitychange'));
}

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function ContextProbe({ onValue }: { onValue: (value: NotificationsContextValue) => void }) {
  const ctx = useNotifications();
  onValue(ctx);
  return (
    <div>
      <span data-testid="unread-count">{ctx.unreadCount}</span>
      <span data-testid="unread-ids">{ctx.unreadItems.map((i) => i.id).join(',')}</span>
      <span data-testid="mutation-version">{ctx.mutationVersion}</span>
      <span data-testid="error">{ctx.error ?? ''}</span>
    </div>
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-12-21T15:05:00Z'));
  applyAuthSession({
    access_token: 'test-token',
    token_type: 'Bearer',
    expires_in: 900,
    user: {
      id: 'user-a',
      display_name: 'Alice',
      email: 'alice@example.com',
      role: 'operator',
      avatar_style: 'emblem',
    },
    attachments: { enabled: true, max_bytes: 1024, part_bytes: 512, single_upload_max_bytes: 1024 },
  });
  Object.defineProperty(document, 'visibilityState', {
    configurable: true,
    value: 'visible',
  });
});

afterEach(() => {
  cleanup();
  clearAuthSession();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('notification formatting & query helpers', () => {
  it('computes jittered poll delay strictly within [10_000, 12_000)', () => {
    expect(NOTIFICATION_POLL_BASE_MS).toBe(10_000);
    expect(NOTIFICATION_POLL_JITTER_MS).toBe(2_000);
    expect(computeNextPollDelayMs(() => 0)).toBe(10_000);
    expect(computeNextPollDelayMs(() => 0.5)).toBe(11_000);
    expect(computeNextPollDelayMs(() => 1)).toBe(11_999);
    expect(computeNextPollDelayMs(() => -0.5)).toBe(10_000);
    expect(computeNextPollDelayMs(() => Number.NaN)).toBe(10_000);
  });

  it('formats notification type labels and timestamps', () => {
    expect(formatNotificationTypeLabel('ticket_created')).toBe('Ticket created');
    expect(formatNotificationTypeLabel('ticket_assigned')).toBe('Assigned to you');
    expect(formatNotificationTypeLabel('ticket_group_assigned')).toBe('Group assigned');
    expect(formatNotificationTypeLabel('ticket_status_changed')).toBe('Status changed');
    expect(formatNotificationTypeLabel('public_comment_added')).toBe('Public comment');
    expect(formatNotificationTypeLabel('internal_comment_added')).toBe('Internal note');
    expect(formatNotificationTypeLabel('priority_escalated')).toBe('Priority escalated');

    expect(formatNotificationRelativeTime('2026-12-21T15:04:30Z')).toBe('just now');
    expect(formatNotificationRelativeTime('2026-12-21T15:00:00Z')).toBe('5m ago');
    expect(formatNotificationRelativeTime('2026-12-21T12:05:00Z')).toBe('3h ago');
    expect(formatNotificationRelativeTime('2026-12-19T15:05:00Z')).toBe('2d ago');
    expect(formatNotificationRelativeTime('2026-12-01T15:05:00Z')).toBe('2026-12-01');

    expect(formatTimestamp('2026-12-21T15:00:00Z')).toBeTruthy();
    expect(formatTimestamp('not-a-date')).toBe('not-a-date');
  });

  it('builds encoded notification list query strings', () => {
    expect(buildNotificationsQuery()).toBe('');
    expect(
      buildNotificationsQuery({
        limit: 50,
        sort: '-created_at',
        filters: ['read:eq:false'],
      }),
    ).toBe('limit=50&s=-created_at&q=read%3Aeq%3Afalse');
  });
});

describe('NotificationsProvider', () => {
  it('fetches unread notifications on mount and schedules next poll with 10s + jitter', async () => {
    const n1 = makeNotification({ id: 'n-1' });
    const fetchMock = vi.fn(async (_input: RequestInfo | URL, _init?: RequestInit) =>
      jsonResponse(makeListResponse([n1], 1)),
    );
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    let latest!: NotificationsContextValue;
    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0.5}>
        <ContextProbe onValue={(v) => { latest = v; }} />
      </NotificationsProvider>,
    );

    await act(async () => {
      await Promise.resolve();
    });

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe(
      '/api/v1/notifications?limit=50&s=-created_at&q=read%3Aeq%3Afalse',
    );
    expect(latest.unreadCount).toBe(1);
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-1']);
    expect(latest.isLoading).toBe(false);

    // At 10_000 ms (before 11_000 ms jittered delay), no second poll yet.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // At 11_000 ms, the second poll fires.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1_000);
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('does not schedule overlapping polls while a fetch is still pending', async () => {
    const first = createDeferred<Response>();
    const second = createDeferred<Response>();
    let callCount = 0;
    const fetchMock = vi.fn(() => {
      callCount += 1;
      return callCount === 1 ? first.promise : second.promise;
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <ContextProbe onValue={() => undefined} />
      </NotificationsProvider>,
    );

    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Even after 30s while the first poll is pending, no second poll starts.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Resolve first poll; timer starts only now (10_000 ms).
    await act(async () => {
      first.resolve(jsonResponse(makeListResponse([])));
      await Promise.resolve();
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(9_999);
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('pauses polling when document is hidden and immediately fetches when visible again', async () => {
    const fetchMock = vi.fn(async () => jsonResponse(makeListResponse([])));
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <ContextProbe onValue={() => undefined} />
      </NotificationsProvider>,
    );

    await act(async () => {
      await Promise.resolve();
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Hide document; advancing time should not trigger polls.
    act(() => {
      setVisibilityState('hidden');
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Show document; should immediately trigger a fetch.
    await act(async () => {
      setVisibilityState('visible');
      await Promise.resolve();
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('ignores a slow in-flight poll for user-a that resolves after switching to user-b or null', async () => {
    const userADeferred = createDeferred<Response>();
    const userBNotification = makeNotification({ id: 'n-b', title: 'For User B' });
    const userANotification = makeNotification({ id: 'n-a', title: 'For User A' });

    let call = 0;
    const fetchMock = vi.fn(() => {
      call += 1;
      if (call === 1) {
        return userADeferred.promise;
      }
      return Promise.resolve(jsonResponse(makeListResponse([userBNotification], 1)));
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    let latest!: NotificationsContextValue;
    const { rerender } = render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <ContextProbe onValue={(v) => { latest = v; }} />
      </NotificationsProvider>,
    );

    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Switch to user-b before user-a's poll resolves.
    rerender(
      <NotificationsProvider userId="user-b" pollRandom={() => 0}>
        <ContextProbe onValue={(v) => { latest = v; }} />
      </NotificationsProvider>,
    );

    await act(async () => {
      await Promise.resolve();
    });
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-b']);
    expect(latest.unreadCount).toBe(1);

    // Now resolve user-a's stale poll: must NOT overwrite user-b's state.
    await act(async () => {
      userADeferred.resolve(jsonResponse(makeListResponse([userANotification], 9)));
      await Promise.resolve();
    });
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-b']);
    expect(latest.unreadCount).toBe(1);

    // Switch to null (sign out): clears state immediately and does not poll.
    rerender(
      <NotificationsProvider userId={null} pollRandom={() => 0}>
        <ContextProbe onValue={(v) => { latest = v; }} />
      </NotificationsProvider>,
    );
    expect(latest.unreadItems).toEqual([]);
    expect(latest.unreadCount).toBe(0);
    expect(screen.getByTestId('unread-count').textContent).toBe('0');
  });

  it('guards optimistic markRead, markAllRead, and removeNotification against racing polls and reconciles failures', async () => {
    const n1 = makeNotification({ id: 'n-1' });
    const n2 = makeNotification({ id: 'n-2' });
    const racingPoll = createDeferred<Response>();
    const racingPollAll = createDeferred<Response>();

    let getCall = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';

      if (method === 'GET' && url.startsWith('/api/v1/notifications')) {
        getCall += 1;
        if (getCall === 1) {
          return jsonResponse(makeListResponse([n1, n2], 2));
        }
        if (getCall === 2) {
          return racingPoll.promise;
        }
        if (getCall === 3) {
          return racingPollAll.promise;
        }
        // Reconciling refresh after failed markRead
        return jsonResponse(makeListResponse([n2], 1));
      }

      if (method === 'PATCH' && url === '/api/v1/notifications/n-1') {
        expect(JSON.parse(String(init?.body))).toEqual({ read: true });
        return jsonResponse({ ...n1, read: true });
      }

      if (method === 'PATCH' && url === '/api/v1/notifications/n-fail') {
        return jsonResponse({ code: 'internal_error', message: 'boom' }, 500);
      }

      if (method === 'POST' && url === '/api/v1/notifications/read-all') {
        return jsonResponse({ updated_count: 1 });
      }

      if (method === 'DELETE' && url === '/api/v1/notifications/n-2') {
        return jsonResponse(null, 204);
      }

      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    let latest!: NotificationsContextValue;
    render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <ContextProbe onValue={(v) => { latest = v; }} />
      </NotificationsProvider>,
    );

    await act(async () => {
      await Promise.resolve();
    });
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-1', 'n-2']);
    expect(latest.unreadCount).toBe(2);
    expect(latest.mutationVersion).toBe(0);

    // Advance timer to start poll #2 (in-flight).
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(getCall).toBe(2);

    // While poll #2 is in-flight, mark n-1 as read.
    await act(async () => {
      await latest.markRead('n-1');
    });
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-2']);
    expect(latest.unreadCount).toBe(1);
    expect(latest.mutationVersion).toBe(1);

    // Now poll #2 resolves with stale [n-1, n-2]; it must NOT resurrect n-1.
    await act(async () => {
      racingPoll.resolve(jsonResponse(makeListResponse([n1, n2], 2)));
      await Promise.resolve();
    });
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-2']);
    expect(latest.unreadCount).toBe(1);

    // Advance timer to start poll #3 (in-flight), then call markAllRead.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(getCall).toBe(3);

    await act(async () => {
      await latest.markAllRead();
    });
    expect(latest.unreadItems).toEqual([]);
    expect(latest.unreadCount).toBe(0);
    expect(latest.mutationVersion).toBe(2);

    // Poll #3 resolves with stale [n-2]; must NOT resurrect n-2.
    await act(async () => {
      racingPollAll.resolve(jsonResponse(makeListResponse([n2], 1)));
      await Promise.resolve();
    });
    expect(latest.unreadItems).toEqual([]);
    expect(latest.unreadCount).toBe(0);

    // Failed markRead triggers a reconciling refresh (getCall #4 -> [n2], unreadCount 1) without throwing.
    await act(async () => {
      await latest.markRead('n-fail');
    });
    expect(getCall).toBe(4);
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-2']);
    expect(latest.unreadCount).toBe(1);

    // removeNotification(id, true) sends DELETE and decrements unreadCount.
    await act(async () => {
      await latest.removeNotification('n-2', true);
    });
    expect(latest.unreadItems).toEqual([]);
    expect(latest.unreadCount).toBe(0);
  });

  it('re-throws on failed removeNotification after triggering refresh, swallows poll errors, and cleans up on unmount', async () => {
    const n1 = makeNotification({ id: 'n-1' });
    let getCall = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      if (method === 'GET' && url.startsWith('/api/v1/notifications')) {
        getCall += 1;
        if (getCall === 1) {
          return jsonResponse({ code: 'service_unavailable', message: 'offline' }, 503);
        }
        return jsonResponse(makeListResponse([n1], 1));
      }
      if (method === 'DELETE' && url === '/api/v1/notifications/n-1') {
        return jsonResponse({ code: 'internal_error', message: 'delete failed' }, 500);
      }
      throw new Error(`Unexpected fetch: ${method} ${url}`);
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    let latest!: NotificationsContextValue;
    const { unmount } = render(
      <NotificationsProvider userId="user-a" pollRandom={() => 0}>
        <ContextProbe onValue={(v) => { latest = v; }} />
      </NotificationsProvider>,
    );

    // First poll fails cleanly into error state (no unhandled rejection).
    await act(async () => {
      await Promise.resolve();
    });
    expect(latest.error).toBe('offline');
    expect(latest.isLoading).toBe(false);

    // Next scheduled poll recovers.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(latest.error).toBeNull();
    expect(latest.unreadItems.map((i) => i.id)).toEqual(['n-1']);
    expect(latest.unreadCount).toBe(1);

    // Failed removeNotification re-throws and triggers a reconciling refresh.
    let caught: unknown;
    await act(async () => {
      try {
        await latest.removeNotification('n-1', true);
      } catch (err) {
        caught = err;
      }
    });
    expect(caught).toBeInstanceOf(Error);
    expect(getCall).toBe(3);

    // Unmount clears the scheduled poll timer so advancing time does not trigger more fetches.
    const callsBeforeUnmount = fetchMock.mock.calls.length;
    unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(30_000);
    });
    expect(fetchMock.mock.calls.length).toBe(callsBeforeUnmount);
  });
});
