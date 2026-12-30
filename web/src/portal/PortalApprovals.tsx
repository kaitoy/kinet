import { AlertCircle, ClipboardCheck } from 'lucide-react';
import { useId, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { ListPager } from '@/components/ui/list-pager';
import { RetryAlert } from '@/components/ui/retry-alert';
import { ApprovalVoteForm } from '@/shared/ApprovalVoteForm';
import { TicketTypeBadge, useDelayedPending } from '@/shared/DesignPrimitives';
import { apiFetch } from '@/shared/api';
import { formatTimestamp } from '@/shared/formatTimestamp';
import type { ListFilter } from '@/shared/listQuery';
import type { ApprovalStatus, PortalApprovalRecord } from '@/shared/types';
import { useAsyncAction } from '@/shared/useAsyncAction';
import { usePortalPage } from './usePortalPage';

const WAITING_ONLY: readonly ListFilter[] = [['actionable', 'eq', 'true']];

const STATUS_LABELS: Record<ApprovalStatus, string> = {
  pending: 'In progress',
  approved: 'Approved',
  rejected: 'Rejected',
  cancelled: 'Withdrawn',
  overridden: 'Overridden',
};

/** Props for {@link PortalApprovals}. */
export interface PortalApprovalsProps {
  /** Returns to the ticket list. */
  onBack: () => void;
}

/**
 * Approvals assigned to the signed-in requester. Shows what the approver may know about each
 * ticket, which they usually cannot open, and lets them approve or reject it.
 */
export function PortalApprovals({ onBack }: PortalApprovalsProps) {
  const [showAll, setShowAll] = useState(false);
  const { page, setPage, loading, error, load, reload } = usePortalPage<PortalApprovalRecord>(
    '/api/v1/portal/approvals',
    'Unable to load your approvals.',
    showAll ? undefined : WAITING_ONLY,
  );
  const [notice, setNotice] = useState<string | null>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);

  const handleDecided = (item: PortalApprovalRecord, decision: 'approve' | 'reject') => {
    setNotice(`You ${decision === 'approve' ? 'approved' : 'rejected'} ${item.ticket_key}.`);
    // The card and its focused button may be gone after the reload.
    headingRef.current?.focus();
    reload();
  };

  const showLoading = useDelayedPending(loading && page === null);
  const items = page?.items ?? [];

  return (
    <Card aria-labelledby="portal-approvals-heading">
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 border-b border-border pb-5">
        <CardTitle>
          <h2
            id="portal-approvals-heading"
            ref={headingRef}
            tabIndex={-1}
            className="text-xl leading-[1.3] font-bold tracking-tight text-foreground outline-none"
          >
            My Approvals
          </h2>
        </CardTitle>
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="outline"
            aria-pressed={showAll}
            onClick={() => {
              setPage(null);
              setShowAll((prev) => !prev);
            }}
          >
            {showAll ? 'Show waiting only' : 'Show all'}
          </Button>
          <Button type="button" variant="outline" onClick={onBack}>
            Back to My Tickets
          </Button>
        </div>
      </CardHeader>
      <CardContent className="space-y-4">
        {error ? <RetryAlert message={error} onRetry={reload} /> : null}
        <p role="status" className="m-0 text-sm text-foreground empty:hidden">
          {showLoading ? 'Loading your approvals...' : notice}
        </p>
        {page && !error && items.length === 0 ? (
          <div className="flex flex-col items-center gap-3 px-4 py-10 text-center text-muted-foreground">
            <ClipboardCheck className="size-6" aria-hidden="true" focusable="false" />
            <p className="max-w-md text-[0.9375rem] leading-relaxed">
              {showAll
                ? 'You have not been asked to approve anything yet.'
                : 'Nothing is waiting for your approval.'}
            </p>
          </div>
        ) : null}
        <ul className="flex flex-col gap-4">
          {items.map((item) => (
            <ApprovalCard
              key={item.id}
              item={item}
              onDecided={(decision) => handleDecided(item, decision)}
            />
          ))}
        </ul>
      </CardContent>
      {page ? (
        <ListPager page={page} size="default" disabled={loading} onOffsetChange={load} />
      ) : null}
    </Card>
  );
}

function ApprovalCard({
  item,
  onDecided,
}: {
  item: PortalApprovalRecord;
  onDecided: (decision: 'approve' | 'reject') => void;
}) {
  const id = useId();
  const { run, pending, error } = useAsyncAction();

  async function decide(decision: 'approve' | 'reject', comment: string) {
    const saved = await run(
      () =>
        apiFetch(`/api/v1/portal/approvals/${encodeURIComponent(item.id)}/decide`, {
          method: 'POST',
          body: JSON.stringify({ decision, comment }),
        }),
      'Your decision could not be saved.',
    );
    if (saved) {
      onDecided(decision);
    }
  }

  return (
    <li
      aria-labelledby={`${id}-title`}
      className="flex flex-col gap-3 rounded-md border border-border bg-card px-4.5 py-4"
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-[0.8125rem] font-semibold tracking-tight text-foreground tabular-nums">
          {item.ticket_key}
        </span>
        <TicketTypeBadge ticketType={item.ticket_type} />
        <Badge variant="outline">{item.ticket_status_label}</Badge>
      </div>
      <h3 id={`${id}-title`} className="text-base leading-snug font-semibold text-foreground">
        {item.ticket_title}
      </h3>
      {item.ticket_description ? (
        <p className="m-0 text-sm break-words whitespace-pre-wrap text-foreground">
          {item.ticket_description}
        </p>
      ) : null}
      <dl className="m-0 grid grid-cols-1 gap-x-5 gap-y-2 text-sm sm:grid-cols-2">
        <Fact label="Approval" value={item.title} />
        <Fact label="Requested by" value={item.requester_name ?? 'Unknown requester'} />
        <Fact label="Approval requested" value={formatTimestamp(item.created_at)} />
        {item.fields.map((field) => (
          <Fact key={field.label} label={field.label} value={field.value} />
        ))}
      </dl>

      {error ? (
        <Alert variant="destructive">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}
      {item.actionable ? (
        <ApprovalVoteForm
          pending={pending}
          onVote={(decision, comment) => void decide(decision, comment)}
        />
      ) : (
        <p className="m-0 border-t border-border pt-3 text-sm break-words text-muted-foreground">
          {describeOutcome(item)}
        </p>
      )}
    </li>
  );
}

function Fact({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <dt className="text-[0.78125rem] font-semibold text-muted-foreground">{label}</dt>
      <dd className="m-0 break-words whitespace-pre-wrap text-foreground">{value}</dd>
    </div>
  );
}

function describeOutcome(item: PortalApprovalRecord): string {
  const overall = `Approval: ${STATUS_LABELS[item.status]}.`;
  if (item.decision === 'pending') {
    return item.status === 'pending' ? 'Waiting for an earlier approval step.' : overall;
  }
  const vote = `You ${item.decision} this`;
  const when = item.decided_at ? ` on ${formatTimestamp(item.decided_at)}` : '';
  return `${vote}${when}${item.comment ? `: ${item.comment}` : ''}. ${overall}`;
}
