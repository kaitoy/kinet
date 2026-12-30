import {
  AlertCircle,
  Ban,
  Check,
  CircleCheck,
  CircleX,
  Clock,
  Plus,
  ShieldAlert,
  Users,
  X,
  type LucideIcon,
} from 'lucide-react';
import { type FormEvent, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { ListMore } from '@/components/ui/list-more';
import { Textarea } from '@/components/ui/textarea';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { formatStatusLabel, getStatusOptions, isClosedStatusFromSchema } from '@/shared/ticketSchema';
import type {
  ApprovalStatus,
  TicketApprovalRecord,
  TicketRecord,
  TicketSchemaBundle,
  UserGroupRecord,
  UserRecord,
} from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import type { GrowingListStatus } from '@/shared/useGrowingList';
import { isCurrentStep } from '../approvals';
import {
  ApproverPicker,
  GatedStatusesField,
  QuorumFields,
  type ApproverSelection,
  type QuorumSelection,
} from './ApprovalFields';

const MAX_COMMENT_CHARS = 2000;

const STATUS_META: Record<ApprovalStatus, { label: string; Icon: LucideIcon; className: string }> = {
  pending: {
    label: 'Pending',
    Icon: Clock,
    className:
      'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
  },
  approved: {
    label: 'Approved',
    Icon: CircleCheck,
    className:
      'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
  },
  rejected: {
    label: 'Rejected',
    Icon: CircleX,
    className:
      'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
  },
  cancelled: { label: 'Cancelled', Icon: Ban, className: 'text-muted-foreground' },
  overridden: {
    label: 'Overridden',
    Icon: ShieldAlert,
    className:
      'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
  },
};

function ApprovalStatusBadge({ status }: { status: ApprovalStatus }) {
  const { label, Icon, className } = STATUS_META[status];
  return (
    <Badge variant="outline" className={className}>
      <Icon className="size-3 shrink-0" aria-hidden="true" focusable="false" />
      <span>{label}</span>
    </Badge>
  );
}

/** Props for {@link ApprovalsPanel}. */
export interface ApprovalsPanelProps {
  /** A Change Request or Request. */
  ticket: TicketRecord;
  /** Its approval steps, cancelled ones included, in step order. */
  approvals: readonly TicketApprovalRecord[];
  /** Set when `approvals` holds only the pages loaded so far. */
  paging?: GrowingListStatus;
  currentUserId: string;
  usersById: Map<string, UserRecord>;
  groups: readonly UserGroupRecord[];
  schema: TicketSchemaBundle;
  readOnly: boolean;
}

/** Which form the panel shows: a new step, an override, or new approvers of a step. */
type OpenForm = { kind: 'add' } | { kind: 'override' } | { kind: 'approvers'; stepId: string };

/**
 * Approval steps of a ticket with their votes. Approvers vote here, operators add steps by hand,
 * and admins step in. Reads synced rows, but writes through the REST API: an approval must not be
 * shown before the server accepted it.
 */
export function ApprovalsPanel({
  ticket,
  approvals,
  paging,
  currentUserId,
  usersById,
  groups,
  schema,
  readOnly,
}: ApprovalsPanelProps) {
  const [form, setForm] = useState<OpenForm | null>(null);
  const [showCancelled, setShowCancelled] = useState(false);
  // Hides the vote controls until the accepted vote has synced back.
  const [votedStepIds, setVotedStepIds] = useState<ReadonlySet<string>>(() => new Set());
  const { run, pending, error } = useAdminRequest();

  const isAdmin = usersById.get(currentUserId)?.role === 'admin';
  const editable =
    !readOnly && !isClosedStatusFromSchema(schema, ticket.ticket_type, ticket.status);
  const live = approvals.filter((step) => step.status !== 'cancelled');
  const cancelledCount = approvals.length - live.length;
  const shown = showCancelled ? approvals : live;
  const details = ticket.details as Record<string, unknown> | null;
  const canOverride =
    editable &&
    isAdmin &&
    ticket.ticket_type === 'change_request' &&
    details?.change_type === 'emergency' &&
    !live.some((step) => step.status === 'overridden');
  const nameOf = (userId: string) => usersById.get(userId)?.display_name ?? userId;
  const users = [...usersById.values()];

  async function submit(path: string, method: string, body?: unknown): Promise<boolean> {
    const saved = await run(path, method, body);
    if (saved) {
      setForm(null);
    }
    return saved;
  }

  async function vote(stepId: string, decision: 'approve' | 'reject', comment: string) {
    if (await submit(`/api/v1/approvals/${stepId}/decide`, 'POST', { decision, comment })) {
      setVotedStepIds((prev) => new Set(prev).add(stepId));
    }
  }

  return (
    <Card className="gap-3 py-4" role="region" aria-label="Approvals">
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 px-4 py-0">
        <CardTitle>
          <h3 className="text-[0.9375rem] font-semibold text-foreground">Approvals</h3>
        </CardTitle>
        <div className="inline-flex gap-2">
          {canOverride && form === null && (
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setForm({ kind: 'override' })}
            >
              <ShieldAlert className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Emergency Override</span>
            </Button>
          )}
          {editable && form === null && (
            <Button
              type="button"
              variant="outline"
              size="compact"
              onClick={() => setForm({ kind: 'add' })}
            >
              <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
              <span>Add Approval</span>
            </Button>
          )}
        </div>
      </CardHeader>
      <CardContent className="flex flex-col gap-3 px-4">
        {error && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}
        {form?.kind === 'add' && (
          <AddApprovalForm
            ticket={ticket}
            schema={schema}
            users={users}
            groups={groups}
            pending={pending}
            onCancel={() => setForm(null)}
            onSubmit={(body) =>
              void submit(`/api/v1/tickets/${ticket.id}/approvals`, 'POST', body)
            }
          />
        )}
        {form?.kind === 'override' && (
          <OverrideForm
            pending={pending}
            onCancel={() => setForm(null)}
            onSubmit={(reason) =>
              void submit(`/api/v1/tickets/${ticket.id}/approvals/override`, 'POST', { reason })
            }
          />
        )}

        {shown.length === 0 ? (
          <p className="m-0 text-sm text-muted-foreground">
            {paging?.loading ? 'Loading...' : 'No approval has been requested.'}
          </p>
        ) : (
          <ol className="m-0 flex list-none flex-col gap-3 p-0">
            {shown.map((step) => {
              const mine = step.decisions.find((d) => d.approver_id === currentUserId);
              const canVote =
                editable &&
                mine?.decision === 'pending' &&
                isCurrentStep(step, approvals) &&
                !votedStepIds.has(step.id);
              const canManage =
                editable && step.status !== 'cancelled' && (isAdmin || !step.from_policy);
              return (
                <li
                  key={step.id}
                  aria-label={`Approval ${step.title}`}
                  className="flex flex-col gap-2 rounded-[var(--radius-control)] border border-border p-3"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-xs text-muted-foreground tabular-nums">
                      Step {step.step_order}
                    </span>
                    <span className="text-sm font-semibold text-foreground">{step.title}</span>
                    <ApprovalStatusBadge status={step.status} />
                    {canManage && (
                      <div className="ms-auto inline-flex gap-2">
                        {step.status === 'pending' && (
                          <Button
                            type="button"
                            variant="outline"
                            size="compact"
                            aria-label={`Change approvers of ${step.title}`}
                            onClick={() => setForm({ kind: 'approvers', stepId: step.id })}
                          >
                            <Users className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                            <span>Approvers</span>
                          </Button>
                        )}
                        <Button
                          type="button"
                          variant="outline"
                          size="compact"
                          disabled={pending}
                          aria-label={`Cancel approval ${step.title}`}
                          onClick={() => void submit(`/api/v1/approvals/${step.id}/cancel`, 'POST')}
                        >
                          <Ban className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                          <span>Cancel</span>
                        </Button>
                      </div>
                    )}
                  </div>
                  <p className="m-0 text-xs text-muted-foreground">
                    Needs {step.required_count} of {step.decisions.length}{' '}
                    {step.decisions.length === 1 ? 'approver' : 'approvers'}. Blocks{' '}
                    {step.gated_statuses
                      .map((status) => formatStatusLabel(schema, ticket.ticket_type, status))
                      .join(', ')}
                    . Requested {formatTimestamp(step.created_at)}.
                  </p>
                  <ul className="m-0 flex list-none flex-col gap-1 p-0">
                    {step.decisions.map((decision) => (
                      <li key={decision.id} className="flex flex-wrap items-baseline gap-x-2 text-sm">
                        <span className="font-medium text-foreground">
                          {nameOf(decision.approver_id)}
                        </span>
                        <span className="text-muted-foreground">
                          {STATUS_META[decision.decision].label}
                        </span>
                        {decision.decided_at && (
                          <time
                            dateTime={decision.decided_at}
                            className="font-mono text-xs text-muted-foreground tabular-nums"
                          >
                            {formatTimestamp(decision.decided_at)}
                          </time>
                        )}
                        {decision.comment && (
                          <span className="w-full break-words whitespace-pre-wrap text-[var(--color-ink-secondary)]">
                            {decision.comment}
                          </span>
                        )}
                      </li>
                    ))}
                  </ul>
                  {form?.kind === 'approvers' && form.stepId === step.id && (
                    <ReplaceApproversForm
                      step={step}
                      users={users}
                      groups={groups}
                      pending={pending}
                      onCancel={() => setForm(null)}
                      onSubmit={(selection) =>
                        void submit(`/api/v1/approvals/${step.id}/approvers`, 'PUT', selection)
                      }
                    />
                  )}
                  {canVote && (
                    <VoteForm
                      pending={pending}
                      onVote={(decision, comment) => void vote(step.id, decision, comment)}
                    />
                  )}
                </li>
              );
            })}
          </ol>
        )}
        {cancelledCount > 0 && (
          <div>
            <Button
              type="button"
              variant="ghost"
              size="compact"
              aria-expanded={showCancelled}
              onClick={() => setShowCancelled((prev) => !prev)}
            >
              {showCancelled ? 'Hide cancelled' : `Show ${cancelledCount} cancelled`}
            </Button>
          </div>
        )}
        {paging && <ListMore list={paging} label="Show more approvals" />}
      </CardContent>
    </Card>
  );
}

interface VoteFormProps {
  pending: boolean;
  onVote: (decision: 'approve' | 'reject', comment: string) => void;
}

function VoteForm({ pending, onVote }: VoteFormProps) {
  const id = useId();
  const [comment, setComment] = useState('');
  return (
    <div className="flex flex-col gap-2 border-t border-border pt-2">
      <Label htmlFor={id}>Comment (required to reject)</Label>
      <Textarea
        id={id}
        rows={2}
        maxLength={MAX_COMMENT_CHARS}
        value={comment}
        onChange={(event) => setComment(event.target.value)}
      />
      <div className="flex gap-2">
        <Button
          type="button"
          size="compact"
          disabled={pending}
          onClick={() => onVote('approve', comment)}
        >
          <Check className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
          <span>Approve</span>
        </Button>
        <Button
          type="button"
          variant="outline"
          size="compact"
          disabled={pending || !comment.trim()}
          onClick={() => onVote('reject', comment)}
        >
          <X className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
          <span>Reject</span>
        </Button>
      </div>
    </div>
  );
}

function FormButtons({
  label,
  disabled,
  onCancel,
}: {
  label: string;
  disabled: boolean;
  onCancel: () => void;
}) {
  return (
    <div className="flex gap-2 sm:col-span-2">
      <Button type="submit" size="compact" disabled={disabled}>
        {label}
      </Button>
      <Button type="button" variant="outline" size="compact" onClick={onCancel}>
        Back
      </Button>
    </div>
  );
}

interface AddApprovalFormProps {
  ticket: TicketRecord;
  schema: TicketSchemaBundle;
  users: readonly UserRecord[];
  groups: readonly UserGroupRecord[];
  pending: boolean;
  onCancel: () => void;
  onSubmit: (body: unknown) => void;
}

function AddApprovalForm({
  ticket,
  schema,
  users,
  groups,
  pending,
  onCancel,
  onSubmit,
}: AddApprovalFormProps) {
  const id = useId();
  const [title, setTitle] = useState('');
  const [approvers, setApprovers] = useState<ApproverSelection>({
    approver_user_ids: [],
    approver_group_ids: [],
  });
  const [quorum, setQuorum] = useState<QuorumSelection>({ quorum_mode: 'any', required_count: '1' });
  const [gated, setGated] = useState<string[]>([]);
  const statusOptions = getStatusOptions(schema, ticket.ticket_type).filter(
    (option) => !option.is_initial && option.option_key !== ticket.status,
  );
  const incomplete =
    gated.length === 0 ||
    approvers.approver_user_ids.length + approvers.approver_group_ids.length === 0;

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    onSubmit({
      title,
      ...approvers,
      quorum_mode: quorum.quorum_mode,
      required_count: Number(quorum.required_count) || null,
      gated_statuses: gated,
    });
  }

  return (
    <form
      aria-label="New approval"
      className="grid grid-cols-1 gap-3 rounded-[var(--radius-control)] border border-border p-3 sm:grid-cols-2"
      onSubmit={handleSubmit}
    >
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${id}-title`}>Title</Label>
        <Input
          id={`${id}-title`}
          required
          maxLength={200}
          value={title}
          onChange={(event) => setTitle(event.target.value)}
        />
      </div>
      <QuorumFields value={quorum} onChange={setQuorum} />
      <div className="sm:col-span-2">
        <ApproverPicker value={approvers} users={users} groups={groups} onChange={setApprovers} />
      </div>
      <div className="sm:col-span-2">
        <GatedStatusesField options={statusOptions} value={gated} onChange={setGated} />
      </div>
      <FormButtons label="Request Approval" disabled={pending || incomplete} onCancel={onCancel} />
    </form>
  );
}

function OverrideForm({
  pending,
  onCancel,
  onSubmit,
}: {
  pending: boolean;
  onCancel: () => void;
  onSubmit: (reason: string) => void;
}) {
  const id = useId();
  const [reason, setReason] = useState('');
  return (
    <form
      aria-label="Emergency override"
      className="flex flex-col gap-2 rounded-[var(--radius-control)] border border-[var(--color-critical-border)] p-3"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit(reason);
      }}
    >
      <Label htmlFor={id}>Why can this change not wait for approval?</Label>
      <Textarea
        id={id}
        rows={2}
        required
        maxLength={MAX_COMMENT_CHARS}
        value={reason}
        onChange={(event) => setReason(event.target.value)}
      />
      <p className="m-0 text-xs text-muted-foreground">
        The override and its reason are recorded in the audit history.
      </p>
      <FormButtons
        label="Override Approvals"
        disabled={pending || !reason.trim()}
        onCancel={onCancel}
      />
    </form>
  );
}

function ReplaceApproversForm({
  step,
  users,
  groups,
  pending,
  onCancel,
  onSubmit,
}: {
  step: TicketApprovalRecord;
  users: readonly UserRecord[];
  groups: readonly UserGroupRecord[];
  pending: boolean;
  onCancel: () => void;
  onSubmit: (selection: ApproverSelection) => void;
}) {
  const [approvers, setApprovers] = useState<ApproverSelection>({
    // Deactivated users cannot be approvers, and those who voted stay in any case.
    approver_user_ids: step.decisions
      .filter((d) => users.some((u) => u.id === d.approver_id && u.is_active))
      .map((d) => d.approver_id),
    approver_group_ids: [],
  });
  return (
    <form
      aria-label={`Approvers of ${step.title}`}
      className="flex flex-col gap-2 border-t border-border pt-2"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit(approvers);
      }}
    >
      <ApproverPicker value={approvers} users={users} groups={groups} onChange={setApprovers} />
      <FormButtons
        label="Save Approvers"
        disabled={
          pending || approvers.approver_user_ids.length + approvers.approver_group_ids.length === 0
        }
        onCancel={onCancel}
      />
    </form>
  );
}
