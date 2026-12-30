import { Check, X } from 'lucide-react';
import { useId, useState } from 'react';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';
import { cn } from '@/lib/utils';
import { MAX_APPROVAL_COMMENT_CHARS } from './ticketTextLimits';

/** Props for {@link ApprovalVoteForm}. */
export interface ApprovalVoteFormProps {
  /** Disables the buttons while a vote is being sent. */
  pending: boolean;
  onVote: (decision: 'approve' | 'reject', comment: string) => void;
  /** Button size of the surrounding workspace. */
  size?: 'default' | 'compact';
}

/** Comment and buttons with which an approver approves or rejects a step. */
export function ApprovalVoteForm({ pending, onVote, size = 'default' }: ApprovalVoteFormProps) {
  const id = useId();
  const [comment, setComment] = useState('');
  const compact = size === 'compact';
  const iconClass = cn('shrink-0', compact ? 'size-3.5' : 'size-4');
  return (
    <div className={cn('flex flex-col gap-2 border-t border-border', compact ? 'pt-2' : 'pt-3')}>
      <Label htmlFor={id}>Comment (required to reject)</Label>
      <Textarea
        id={id}
        rows={2}
        maxLength={MAX_APPROVAL_COMMENT_CHARS}
        value={comment}
        onChange={(event) => setComment(event.target.value)}
      />
      <div className="flex flex-wrap gap-2">
        <Button
          type="button"
          size={size}
          disabled={pending}
          onClick={() => onVote('approve', comment)}
        >
          <Check className={iconClass} aria-hidden="true" focusable="false" />
          <span>Approve</span>
        </Button>
        <Button
          type="button"
          variant="outline"
          size={size}
          disabled={pending || !comment.trim()}
          onClick={() => onVote('reject', comment)}
        >
          <X className={iconClass} aria-hidden="true" focusable="false" />
          <span>Reject</span>
        </Button>
      </div>
    </div>
  );
}
