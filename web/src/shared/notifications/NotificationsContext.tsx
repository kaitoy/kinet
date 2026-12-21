import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type JSX,
  type ReactNode,
} from 'react';
import { getErrorMessage } from '@/shared/api';
import type { NotificationRecord } from '@/shared/types';
import {
  deleteNotification,
  listNotifications,
  markAllNotificationsRead,
  updateNotificationRead,
} from './api';
import { computeNextPollDelayMs } from './format';

/** Shared unread notification state and actions exposed by {@link NotificationsProvider}. */
export interface NotificationsContextValue {
  /** Up to 50 newest unread notifications for the signed-in user. */
  unreadItems: NotificationRecord[];
  /** Total count of unread notifications for the signed-in user. */
  unreadCount: number;
  /** `true` while the initial unread fetch for the current user is in flight. */
  isLoading: boolean;
  /** Error message from the most recent failed poll, or `null` when healthy. */
  error: string | null;
  /** Monotonic counter incremented on every optimistic mutation so history views can resync. */
  mutationVersion: number;
  /** Immediately fetches unread notifications and resets the poll timer. */
  refresh: () => Promise<void>;
  /**
   * Optimistically marks a single notification as read and persists via `PATCH`.
   * On API error, triggers a silent reconciling {@link refresh} and resolves cleanly
   * so dropdown callers do not crash.
   */
  markRead: (id: string) => Promise<void>;
  /**
   * Optimistically marks all unread notifications as read and persists via `POST /read-all`.
   * On API error, triggers a silent reconciling {@link refresh} and resolves cleanly
   * so dropdown callers do not crash.
   */
  markAllRead: () => Promise<void>;
  /**
   * Optimistically removes a notification and persists via `DELETE`.
   * On API error, triggers a reconciling {@link refresh} and re-throws the error
   * so history views can display an error alert.
   */
  removeNotification: (id: string, wasUnread: boolean) => Promise<void>;
}

/** Props for {@link NotificationsProvider}. */
export interface NotificationsProviderProps {
  /** Signed-in user ID, or `null` when signed out (disables polling and clears state). */
  userId: string | null;
  /** Optional random generator in `[0, 1)` for deterministic jitter in tests. */
  pollRandom?: () => number;
  /** Descendant components that consume notification state via {@link useNotifications}. */
  children: ReactNode;
}

const NotificationsContext = createContext<NotificationsContextValue | null>(null);

const UNREAD_POLL_PARAMS = {
  limit: 50,
  sort: '-created_at',
  filters: ['read:eq:false'],
} as const;

/**
 * Provides unread system notification state backed by chained `10s + [0, 2s)` jitter polling.
 *
 * Pauses polling while `document.visibilityState === 'hidden'`, immediately refreshes when the
 * tab becomes visible again, and guards against user-switch and optimistic-mutation races.
 */
export function NotificationsProvider({
  userId,
  pollRandom,
  children,
}: NotificationsProviderProps): JSX.Element {
  const [unreadItems, setUnreadItems] = useState<NotificationRecord[]>([]);
  const [unreadCount, setUnreadCount] = useState<number>(0);
  const [isLoading, setIsLoading] = useState<boolean>(Boolean(userId));
  const [error, setError] = useState<string | null>(null);
  const [mutationVersion, setMutationVersion] = useState<number>(0);

  const mountedRef = useRef<boolean>(true);
  const userIdRef = useRef<string | null>(userId);
  const pollRandomRef = useRef<(() => number) | undefined>(pollRandom);
  const mutationEpochRef = useRef<number>(0);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const abortControllerRef = useRef<AbortController | null>(null);

  pollRandomRef.current = pollRandom;

  const clearScheduledTimer = useCallback(() => {
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const abortInFlightPoll = useCallback(() => {
    if (abortControllerRef.current) {
      abortControllerRef.current.abort();
      abortControllerRef.current = null;
    }
  }, []);

  const runPoll = useCallback(async (): Promise<void> => {
    const targetUserId = userIdRef.current;
    if (!targetUserId || !mountedRef.current) {
      return;
    }

    clearScheduledTimer();

    const startEpoch = mutationEpochRef.current;
    const controller = new AbortController();
    abortControllerRef.current = controller;

    try {
      const response = await listNotifications(UNREAD_POLL_PARAMS, controller.signal);
      if (
        !mountedRef.current ||
        controller.signal.aborted ||
        userIdRef.current !== targetUserId ||
        mutationEpochRef.current !== startEpoch
      ) {
        return;
      }
      setUnreadItems(response.items);
      setUnreadCount(response.unread_count);
      setError(null);
      setIsLoading(false);
    } catch (err) {
      if (
        !mountedRef.current ||
        controller.signal.aborted ||
        userIdRef.current !== targetUserId ||
        mutationEpochRef.current !== startEpoch
      ) {
        return;
      }
      setError(getErrorMessage(err, 'Failed to load notifications'));
      setIsLoading(false);
    } finally {
      if (abortControllerRef.current === controller) {
        abortControllerRef.current = null;
      }
      const isVisible =
        typeof document === 'undefined' || document.visibilityState !== 'hidden';
      if (
        mountedRef.current &&
        !controller.signal.aborted &&
        userIdRef.current === targetUserId &&
        isVisible
      ) {
        const delayMs = computeNextPollDelayMs(pollRandomRef.current);
        timerRef.current = setTimeout(() => {
          timerRef.current = null;
          void runPoll();
        }, delayMs);
      }
    }
  }, [clearScheduledTimer]);

  const refresh = useCallback(async (): Promise<void> => {
    clearScheduledTimer();
    abortInFlightPoll();
    await runPoll();
  }, [abortInFlightPoll, clearScheduledTimer, runPoll]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearScheduledTimer();
      abortInFlightPoll();
    };
  }, [abortInFlightPoll, clearScheduledTimer]);

  useEffect(() => {
    clearScheduledTimer();
    abortInFlightPoll();
    userIdRef.current = userId;
    mutationEpochRef.current += 1;

    setUnreadItems([]);
    setUnreadCount(0);
    setError(null);

    if (!userId) {
      setIsLoading(false);
      return;
    }

    setIsLoading(true);
    if (typeof document === 'undefined' || document.visibilityState !== 'hidden') {
      void runPoll();
    }

    const handleVisibilityChange = () => {
      if (document.visibilityState === 'hidden') {
        clearScheduledTimer();
        return;
      }
      if (userIdRef.current && !abortControllerRef.current) {
        clearScheduledTimer();
        void runPoll();
      }
    };

    document.addEventListener('visibilitychange', handleVisibilityChange);
    return () => {
      document.removeEventListener('visibilitychange', handleVisibilityChange);
      clearScheduledTimer();
      abortInFlightPoll();
    };
  }, [userId, abortInFlightPoll, clearScheduledTimer, runPoll]);

  const markRead = useCallback(
    async (id: string): Promise<void> => {
      mutationEpochRef.current += 1;
      setUnreadItems((prev) => prev.filter((item) => item.id !== id));
      setUnreadCount((prev) => Math.max(0, prev - 1));
      setMutationVersion((v) => v + 1);

      try {
        await updateNotificationRead(id, true);
      } catch {
        await refresh();
      }
    },
    [refresh],
  );

  const markAllRead = useCallback(async (): Promise<void> => {
    mutationEpochRef.current += 1;
    setUnreadItems([]);
    setUnreadCount(0);
    setMutationVersion((v) => v + 1);

    try {
      await markAllNotificationsRead();
    } catch {
      await refresh();
    }
  }, [refresh]);

  const removeNotification = useCallback(
    async (id: string, wasUnread: boolean): Promise<void> => {
      mutationEpochRef.current += 1;
      setUnreadItems((prev) => prev.filter((item) => item.id !== id));
      if (wasUnread) {
        setUnreadCount((prev) => Math.max(0, prev - 1));
      }
      setMutationVersion((v) => v + 1);

      try {
        await deleteNotification(id);
      } catch (err) {
        void refresh();
        throw err;
      }
    },
    [refresh],
  );

  const value = useMemo<NotificationsContextValue>(
    () => ({
      unreadItems,
      unreadCount,
      isLoading,
      error,
      mutationVersion,
      refresh,
      markRead,
      markAllRead,
      removeNotification,
    }),
    [
      unreadItems,
      unreadCount,
      isLoading,
      error,
      mutationVersion,
      refresh,
      markRead,
      markAllRead,
      removeNotification,
    ],
  );

  return <NotificationsContext.Provider value={value}>{children}</NotificationsContext.Provider>;
}

/**
 * Returns the nearest {@link NotificationsContextValue}.
 * Throws if called outside a {@link NotificationsProvider}.
 */
export function useNotifications(): NotificationsContextValue {
  const ctx = useContext(NotificationsContext);
  if (!ctx) {
    throw new Error('useNotifications must be used within a NotificationsProvider');
  }
  return ctx;
}
