import { AlertCircle } from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Card } from '@/components/ui/card';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import { WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import type { ImpersonationRecord } from '@/shared/types';
import { usePlatformList } from './usePlatformList';

function endLabel(record: ImpersonationRecord): string {
  if (record.ended_at) {
    return new Date(record.ended_at).toLocaleString();
  }
  return record.in_progress ? 'In progress' : 'Session expired';
}

/** Read-only history of who acted as whom, and when. */
export function ImpersonationsView() {
  const { items, error } = usePlatformList<ImpersonationRecord>('/api/v1/platform/impersonations');
  return (
    <section aria-label="Impersonation History" className="flex flex-col gap-3.5">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader title="Impersonation History" />
        <p className="text-[0.8125rem] text-muted-foreground">
          Changes made while impersonating are recorded under the impersonated user. Compare their
          time with this list to find who made them. The 200 most recent entries are shown.
        </p>
      </Card>

      {error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}

      <Card className="gap-0 overflow-x-auto p-0">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Super admin</TableHead>
              <TableHead>Acted as</TableHead>
              <TableHead>Tenant</TableHead>
              <TableHead>Started</TableHead>
              <TableHead>Ended</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {items?.map((record) => (
              <TableRow key={record.id}>
                <TableCell>{record.impersonator_name}</TableCell>
                <TableCell>
                  {record.target_name}{' '}
                  <span className="font-mono text-xs text-muted-foreground">
                    {record.target_email}
                  </span>
                </TableCell>
                <TableCell>{record.tenant_name}</TableCell>
                <TableCell>{new Date(record.started_at).toLocaleString()}</TableCell>
                <TableCell>{endLabel(record)}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
        {items?.length === 0 && (
          <p className="p-4 text-sm text-muted-foreground">Nobody has been impersonated yet.</p>
        )}
      </Card>
    </section>
  );
}
