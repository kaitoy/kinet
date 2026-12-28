/** Channel name used to synchronize authentication session transitions across browser tabs. */
export const AUTH_SESSION_CHANNEL_NAME = 'kinet-auth-session';

/**
 * Cross-tab session message broadcast over `BroadcastChannel` whenever a tab signs out or
 * switches to a different user, tenant, or impersonation identity.
 */
export type SessionBroadcastMessage =
  | {
      type: 'signed_out';
      senderId: string;
    }
  | {
      type: 'session_changed';
      senderId: string;
      identityKey: string;
      preserveFilename: string | null;
    };

function createTabSenderId(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID();
  }
  return `tab-${Date.now()}-${Math.random().toString(36).slice(2)}`;
}

const TAB_SENDER_ID = createTabSenderId();

/** Returns the unique identifier of the current browser tab for broadcast self-filtering. */
export function getTabSessionSenderId(): string {
  return TAB_SENDER_ID;
}

function postSessionBroadcast(message: SessionBroadcastMessage): void {
  if (typeof BroadcastChannel === 'undefined') {
    return;
  }
  let channel: BroadcastChannel | null = null;
  try {
    channel = new BroadcastChannel(AUTH_SESSION_CHANNEL_NAME);
    channel.postMessage(message);
  } catch {
    // Ignore environments where BroadcastChannel creation or posting is unavailable.
  } finally {
    try {
      channel?.close();
    } catch {
      // Ignore close errors.
    }
  }
}

/** Announces to other tabs in the same origin that the active session has ended. */
export function broadcastSignedOut(): void {
  postSessionBroadcast({
    type: 'signed_out',
    senderId: TAB_SENDER_ID,
  });
}

/**
 * Announces to other tabs in the same origin that the active session switched to `identityKey`.
 * `preserveFilename` indicates the local workbench database file belonging to the new identity,
 * or `null` when the new session does not use the Operator Workbench.
 */
export function broadcastSessionChanged(
  identityKey: string,
  preserveFilename: string | null = null,
): void {
  postSessionBroadcast({
    type: 'session_changed',
    senderId: TAB_SENDER_ID,
    identityKey,
    preserveFilename,
  });
}

function parseSessionBroadcastMessage(data: unknown): SessionBroadcastMessage | null {
  if (!data || typeof data !== 'object') {
    return null;
  }
  const candidate = data as Record<string, unknown>;
  if (typeof candidate.senderId !== 'string' || candidate.senderId === TAB_SENDER_ID) {
    return null;
  }
  if (candidate.type === 'signed_out') {
    return {
      type: 'signed_out',
      senderId: candidate.senderId,
    };
  }
  if (
    candidate.type === 'session_changed' &&
    typeof candidate.identityKey === 'string' &&
    candidate.identityKey.length > 0
  ) {
    const preserveFilename =
      typeof candidate.preserveFilename === 'string' ? candidate.preserveFilename : null;
    return {
      type: 'session_changed',
      senderId: candidate.senderId,
      identityKey: candidate.identityKey,
      preserveFilename,
    };
  }
  return null;
}

/**
 * Subscribes to cross-tab session transitions announced via `BroadcastChannel`.
 * Gracefully returns a no-op unsubscribe function when `BroadcastChannel` is unavailable.
 */
export function subscribeSessionBroadcast(
  listener: (message: SessionBroadcastMessage) => void,
): () => void {
  if (typeof BroadcastChannel === 'undefined') {
    return () => undefined;
  }

  let channel: BroadcastChannel;
  try {
    channel = new BroadcastChannel(AUTH_SESSION_CHANNEL_NAME);
  } catch {
    return () => undefined;
  }

  const handleMessage = (event: MessageEvent<unknown>) => {
    const parsed = parseSessionBroadcastMessage(event?.data);
    if (parsed) {
      listener(parsed);
    }
  };

  if (typeof channel.addEventListener === 'function') {
    channel.addEventListener('message', handleMessage);
  } else {
    channel.onmessage = handleMessage;
  }

  return () => {
    try {
      if (typeof channel.removeEventListener === 'function') {
        channel.removeEventListener('message', handleMessage);
      } else if (channel.onmessage === handleMessage) {
        channel.onmessage = null;
      }
      channel.close();
    } catch {
      // Ignore cleanup errors.
    }
  };
}
