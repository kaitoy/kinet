import type { TicketApprovalRecord } from '@/shared/types';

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

/** Whether editing the title, description, or details would void an approval already given. */
export function editVoidsApproval(steps: readonly TicketApprovalRecord[]): boolean {
  return (
    !steps.some((step) => step.status === 'overridden') &&
    steps.some(
      (step) =>
        (step.status === 'approved' || step.status === 'pending') &&
        step.decisions.some((decision) => decision.decision === 'approved'),
    )
  );
}
