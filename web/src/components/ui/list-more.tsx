import { Button } from '@/components/ui/button';
import { RetryAlert } from '@/components/ui/retry-alert';

/** Props for {@link ListMore}. */
export interface ListMoreProps {
  /** Load state of the list, as returned by `useGrowingList`. */
  list: { hasMore: boolean; loading: boolean; error: string | null; loadMore: () => void };
  /** Button text, for example `Show older comments`. */
  label: string;
  /** Button size: `compact` in dense workspaces (default), `default` in the Requester Portal. */
  size?: 'compact' | 'default';
}

/**
 * Button that loads the next page of a growing list, or the error of the last page with a Retry
 * button. Renders nothing once the whole list is loaded.
 */
export function ListMore({ list, label, size = 'compact' }: ListMoreProps) {
  if (list.error) {
    return <RetryAlert message={list.error} onRetry={list.loadMore} size={size} />;
  }
  if (!list.hasMore) {
    return null;
  }
  return (
    <Button
      type="button"
      variant="outline"
      size={size}
      className="self-center"
      disabled={list.loading}
      onClick={list.loadMore}
    >
      {list.loading ? 'Loading...' : label}
    </Button>
  );
}
