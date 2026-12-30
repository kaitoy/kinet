import type { TicketApprovalRecord, TicketRecord } from '@/shared/types';

/** Whether an approver may vote on `step` now, given all approval steps of its ticket. */
export function isCurrentStep(
  step: TicketApprovalRecord,
  steps: readonly TicketApprovalRecord[],
): boolean {
  return (
    step.status === 'pending' &&
    !steps.some((other) => other.status === 'pending' && other.step_order < step.step_order)
  );
}

/**
 * Returns the step that keeps a ticket in `from` out of `to`, if any. The API also checks the
 * approval policies, which are not synced.
 */
export function findBlockingStep<
  T extends Pick<TicketApprovalRecord, 'status' | 'gated_statuses'>,
>(steps: readonly T[], from: string, to: string): T | undefined {
  return steps.find(
    (step) =>
      (step.status === 'pending' || step.status === 'rejected') &&
      step.gated_statuses.includes(to) &&
      !step.gated_statuses.includes(from),
  );
}

/** Whether a ticket is an emergency change, whose approvals an admin can override. */
export function isEmergencyChange(ticket: Pick<TicketRecord, 'ticket_type' | 'details'>): boolean {
  const details = ticket.details as Record<string, unknown> | null;
  return ticket.ticket_type === 'change_request' && details?.change_type === 'emergency';
}

/**
 * Whether an edit of the title, description, or details voids an approval already given, or an
 * override. `emergency` tells whether the edited ticket is an emergency change: an override lasts
 * as long as it is one.
 */
export function editVoidsApproval(
  steps: readonly TicketApprovalRecord[],
  emergency: boolean,
): boolean {
  if (steps.some((step) => step.status === 'overridden')) {
    return !emergency;
  }
  return steps.some(
    (step) =>
      (step.status === 'approved' || step.status === 'pending') &&
      step.decisions.some((decision) => decision.decision === 'approved'),
  );
}
