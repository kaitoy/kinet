import { useMemo } from 'react';
import type { TicketQueueRecord, TicketSchemaBundle, UserGroupRecord } from '@/shared/types';
import { useTicketCounts, type TicketListFilters } from './sync/queries';

/** Sidebar entries beyond All Tickets and the ticket types: built-in shortcuts and custom queues. */
export type SidebarQueueView =
  | 'mine'
  | 'my_groups'
  | 'unassigned'
  | 'watching'
  | 'my_approvals'
  | `queue:${string}`;

/** A built-in shortcut or custom queue with its list filters and live active ticket count. */
export interface SidebarQueue {
  view: SidebarQueueView;
  label: string;
  prefix: string;
  filters: TicketListFilters;
  count: number;
}

type SidebarQueueEntry = Omit<SidebarQueue, 'count'>;

/**
 * Returns the built-in "Assigned to Me", "My Groups", "Unassigned", "Watching", and "Pending My Approval" shortcuts followed by the
 * active `queues` visible to `userId` (global ones and those of groups the user belongs to),
 * each with a local active ticket count.
 */
export function useSidebarQueues(
  userId: string,
  groups: readonly UserGroupRecord[],
  queues: readonly TicketQueueRecord[],
  schema: TicketSchemaBundle,
): SidebarQueue[] {
  const entries = useMemo((): SidebarQueueEntry[] => {
    const myGroupIds = groups.filter((g) => g.member_ids.includes(userId)).map((g) => g.id);
    const custom = queues
      .filter((q) => q.is_active && (!q.group_id || myGroupIds.includes(q.group_id)))
      .map((q): SidebarQueueEntry => ({
        view: `queue:${q.id}`,
        label: q.name,
        prefix: 'Q',
        filters: { ...q.filter_definition },
      }));
    return [
      { view: 'mine', label: 'Assigned to Me', prefix: 'ME', filters: { assigneeId: userId } },
      {
        view: 'my_groups',
        label: 'My Groups',
        prefix: 'MYG',
        filters: { assigneeGroupId: myGroupIds },
      },
      {
        view: 'unassigned',
        label: 'Unassigned',
        prefix: 'UNA',
        filters: { assigneeId: 'unassigned', assigneeGroupId: 'unassigned' },
      },
      { view: 'watching', label: 'Watching', prefix: 'WAT', filters: { watcherId: userId } },
      {
        view: 'my_approvals',
        label: 'Pending My Approval',
        prefix: 'APR',
        filters: { approverId: userId },
      },
      ...custom,
    ];
  }, [groups, queues, userId]);

  const filterSets = useMemo(() => entries.map((e) => e.filters), [entries]);
  const counts = useTicketCounts(filterSets, schema);
  return useMemo(
    () => entries.map((e, i) => ({ ...e, count: counts[i] ?? 0 })),
    [entries, counts],
  );
}
