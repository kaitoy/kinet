import { AlertCircle, RotateCcw } from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';

/** Props for {@link RetryAlert}. */
export interface RetryAlertProps {
  message: string;
  /** Tries the failed load again; without it no Retry button is shown. */
  onRetry?: () => void;
  /** Button size: `default` (default), or `compact` in dense workspaces. */
  size?: 'compact' | 'default';
}

/** Error of a failed load with a Retry button. */
export function RetryAlert({ message, onRetry, size = 'default' }: RetryAlertProps) {
  return (
    <Alert variant="destructive">
      <AlertCircle aria-hidden="true" focusable="false" />
      <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-3">
        <span>{message}</span>
        {onRetry ? (
          <Button type="button" variant="outline" size={size} onClick={onRetry}>
            <RotateCcw className="size-4" aria-hidden="true" focusable="false" />
            <span>Retry</span>
          </Button>
        ) : null}
      </AlertDescription>
    </Alert>
  );
}
