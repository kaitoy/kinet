import { AlertCircle } from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Card } from '@/components/ui/card';
import { WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import type { ImpersonationRecord } from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { usePlatformResource } from '@/shared/usePlatformResource';
import { type PlatformColumn, PlatformTable } from './PlatformTable';

const END_STATES = { ended: 'Ended', in_progress: 'In progress', expired: 'Session expired' };

function endState(record: ImpersonationRecord): keyof typeof END_STATES {
  if (record.ended_at) {
    return 'ended';
  }
  return record.in_progress ? 'in_progress' : 'expired';
}

const COLUMNS: readonly PlatformColumn<ImpersonationRecord>[] = [
  {
    id: 'impersonator',
    header: 'Super admin',
    value: (record) => record.impersonator_name,
    filter: { kind: 'text', placeholder: 'Filter super admin...' },
    cell: (record) => record.impersonator_name,
  },
  {
    id: 'target',
    header: 'Acted as',
    value: (record) => `${record.target_name} ${record.target_email}`,
    filter: { kind: 'text', placeholder: 'Filter name or email...' },
    cell: (record) => (
      <>
        {record.target_name}{' '}
        <span className="font-mono text-xs text-muted-foreground">{record.target_email}</span>
      </>
    ),
  },
  {
    id: 'tenant',
    header: 'Tenant',
    value: (record) => record.tenant_name,
    filter: { kind: 'text', placeholder: 'Filter tenant...' },
    cell: (record) => record.tenant_name,
  },
  {
    id: 'started_at',
    header: 'Started',
    value: (record) => Date.parse(record.started_at),
    noTruncate: true,
    className: 'font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums',
    cell: (record) => formatTimestamp(record.started_at),
  },
  {
    id: 'ended_at',
    header: 'Ended',
    // One without an end time sorts as the latest.
    value: (record) => (record.ended_at ? Date.parse(record.ended_at) : Infinity),
    filterValue: endState,
    filter: {
      kind: 'select',
      options: Object.entries(END_STATES).map(([value, label]) => ({ value, label })),
    },
    noTruncate: true,
    className: 'font-mono text-xs text-[var(--color-ink-secondary)] tabular-nums',
    cell: (record) =>
      record.ended_at ? formatTimestamp(record.ended_at) : END_STATES[endState(record)],
  },
];

/** Read-only history of who acted as whom, and when. */
export function ImpersonationsView() {
  const list = usePlatformResource<ImpersonationRecord[]>('/api/v1/platform/impersonations');
  return (
    <section aria-label="Impersonation History" className="flex flex-col gap-3.5">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader title="Impersonation History" />
        <p className="text-[0.8125rem] text-muted-foreground">
          Changes made while impersonating are recorded under the impersonated user. Compare their
          time with this list to find who made them. The 200 most recent entries are shown.
        </p>
      </Card>

      {list.error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{list.error}</AlertDescription>
        </Alert>
      )}

      <Card className="flex min-w-0 flex-col gap-0 overflow-hidden py-0">
        <PlatformTable
          list={list}
          columns={COLUMNS}
          caption="Impersonation history"
          emptyMessage="Nobody has been impersonated yet."
        />
      </Card>
    </section>
  );
}
