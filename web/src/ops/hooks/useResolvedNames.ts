import { useEffect, useMemo, useState } from 'react';
import { apiFetch } from '@/shared/api';
import { normalizeAvatarStyle } from '@/shared/avatarGenerator';
import type {
  ResolvedTicketName,
  ResolvedUserName,
  TicketRecord,
  UserRecord,
} from '@/shared/types';

/**
 * Resolve a batch of user UUIDs to `{ id, display_name, avatar_style }` via
 * `POST /api/v1/users/resolve-names`. Unknown IDs are silently omitted by the API.
 */
export async function resolveUsers(
  ids: Iterable<string>,
  signal?: AbortSignal,
): Promise<Map<string, ResolvedUserName>> {
  const unique = [...new Set([...ids].filter(Boolean))];
  if (unique.length === 0) {
    return new Map();
  }
  const rows = await apiFetch<ResolvedUserName[]>('/api/v1/users/resolve-names', {
    method: 'POST',
    body: JSON.stringify({ ids: unique }),
    ...(signal ? { signal } : {}),
  });
  return new Map(
    rows.map((entry) => [
      entry.id,
      {
        id: entry.id,
        display_name: entry.display_name,
        avatar_style: normalizeAvatarStyle(entry.avatar_style),
        avatar_updated_at: entry.avatar_updated_at ?? null,
        is_automation: entry.is_automation ?? false,
      },
    ]),
  );
}

/**
 * Resolve a batch of user UUIDs to display names via `POST /api/v1/users/resolve-names`.
 * Unknown IDs are silently omitted by the API so callers can fall back to the raw ID.
 */
export async function resolveUserNames(
  ids: Iterable<string>,
  signal?: AbortSignal,
): Promise<Map<string, string>> {
  const resolved = await resolveUsers(ids, signal);
  return new Map(Array.from(resolved.entries(), ([id, entry]) => [id, entry.display_name]));
}

/**
 * Resolve a batch of ticket UUIDs to `{ id, ticket_key, title }` via
 * `POST /api/v1/tickets/resolve-names` (includes archived tickets).
 */
export async function resolveTicketNames(
  ids: Iterable<string>,
  signal?: AbortSignal,
): Promise<Map<string, ResolvedTicketName>> {
  const unique = [...new Set([...ids].filter(Boolean))];
  if (unique.length === 0) {
    return new Map();
  }
  const rows = await apiFetch<ResolvedTicketName[]>(
    '/api/v1/tickets/resolve-names',
    {
      method: 'POST',
      body: JSON.stringify({ ids: unique }),
      ...(signal ? { signal } : {}),
    },
  );
  return new Map(rows.map((entry) => [entry.id, entry]));
}

/**
 * Resolve user IDs to `{ id, display_name, avatar_style }`, preferring already-known
 * `usersById` entries and batch-fetching only missing IDs via `POST /api/v1/users/resolve-names`.
 */
export function useResolvedUsers(
  ids: Iterable<string | null | undefined>,
  knownUsersById?: Map<string, UserRecord>,
): Map<string, ResolvedUserName> {
  // Store `null` for IDs the server silently omitted so they are not re-fetched in a loop.
  const [fetched, setFetched] = useState<Map<string, ResolvedUserName | null>>(() => new Map());

  const missingKey = useMemo(() => {
    const missing: string[] = [];
    for (const id of ids) {
      if (!id) {
        continue;
      }
      if (knownUsersById?.has(id) || fetched.has(id)) {
        continue;
      }
      missing.push(id);
    }
    return [...new Set(missing)].sort().join(',');
  }, [ids, knownUsersById, fetched]);

  useEffect(() => {
    if (!missingKey) {
      return;
    }
    const requestedIds = missingKey.split(',');
    const controller = new AbortController();
    void resolveUsers(requestedIds, controller.signal)
      .then((resolved) => {
        if (controller.signal.aborted) {
          return;
        }
        setFetched((prev) => {
          const next = new Map(prev);
          for (const id of requestedIds) {
            next.set(id, resolved.get(id) ?? null);
          }
          return next;
        });
      })
      .catch(() => {
        // Best-effort lookup; UI falls back to raw UUID.
      });
    return () => {
      controller.abort();
    };
  }, [missingKey]);

  return useMemo(() => {
    const merged = new Map<string, ResolvedUserName>();
    for (const [id, entry] of fetched) {
      if (entry !== null) {
        merged.set(id, entry);
      }
    }
    if (knownUsersById) {
      for (const [id, user] of knownUsersById) {
        merged.set(id, {
          id: user.id,
          display_name: user.display_name,
          avatar_style: normalizeAvatarStyle(user.avatar_style),
          avatar_updated_at: user.avatar_updated_at ?? null,
        });
      }
    }
    return merged;
  }, [fetched, knownUsersById]);
}

/**
 * Resolve user IDs referenced in audit history diffs to display names, preferring already-known
 * `usersById` entries and batch-fetching only missing IDs via `POST /api/v1/users/resolve-names`.
 * Best-effort: failures leave unresolved IDs absent so callers fall back to raw UUIDs.
 */
export function useResolvedUserNames(
  ids: Iterable<string | null | undefined>,
  knownUsersById?: Map<string, UserRecord>,
): Map<string, string> {
  const resolvedUsers = useResolvedUsers(ids, knownUsersById);
  return useMemo(
    () => new Map(Array.from(resolvedUsers.entries(), ([id, entry]) => [id, entry.display_name])),
    [resolvedUsers],
  );
}

/**
 * Resolve ticket IDs referenced in audit history diffs (e.g. `target_ticket_id`) to their
 * `ticket_key` and `title`, preferring locally known tickets and batch-fetching missing or
 * archived IDs via `POST /api/v1/tickets/resolve-names`.
 */
export function useResolvedTicketNames(
  ids: Iterable<string | null | undefined>,
  knownTickets?: readonly TicketRecord[],
): Map<string, ResolvedTicketName> {
  // Store `null` for IDs the server silently omitted so they are not re-fetched in a loop.
  const [fetched, setFetched] = useState<Map<string, ResolvedTicketName | null>>(() => new Map());

  const knownMap = useMemo(() => {
    const map = new Map<string, ResolvedTicketName>();
    if (knownTickets) {
      for (const ticket of knownTickets) {
        map.set(ticket.id, {
          id: ticket.id,
          ticket_key: ticket.ticket_key,
          title: ticket.title,
        });
      }
    }
    return map;
  }, [knownTickets]);

  const missingKey = useMemo(() => {
    const missing: string[] = [];
    for (const id of ids) {
      if (!id) {
        continue;
      }
      if (knownMap.has(id) || fetched.has(id)) {
        continue;
      }
      missing.push(id);
    }
    return [...new Set(missing)].sort().join(',');
  }, [ids, knownMap, fetched]);

  useEffect(() => {
    if (!missingKey) {
      return;
    }
    const requestedIds = missingKey.split(',');
    const controller = new AbortController();
    void resolveTicketNames(requestedIds, controller.signal)
      .then((resolved) => {
        if (controller.signal.aborted) {
          return;
        }
        setFetched((prev) => {
          const next = new Map(prev);
          for (const id of requestedIds) {
            next.set(id, resolved.get(id) ?? null);
          }
          return next;
        });
      })
      .catch(() => {
        // Best-effort lookup; UI falls back to raw UUID.
      });
    return () => {
      controller.abort();
    };
  }, [missingKey]);

  return useMemo(() => {
    const merged = new Map<string, ResolvedTicketName>();
    for (const [id, ticket] of fetched) {
      if (ticket !== null) {
        merged.set(id, ticket);
      }
    }
    for (const [id, ticket] of knownMap) {
      merged.set(id, ticket);
    }
    return merged;
  }, [fetched, knownMap]);
}
