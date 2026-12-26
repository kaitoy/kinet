import { ChevronLeft, ChevronRight } from 'lucide-react';
import { Button } from '@/components/ui/button';

/** Props for {@link ListPager}. */
export interface ListPagerProps {
  /** Page on display, as returned by a list endpoint. */
  page: { items: readonly unknown[]; total: number; limit: number; offset: number };
  /** Blocks both buttons, for example while another page loads. */
  disabled?: boolean;
  /** Button size: `compact` in dense workspaces (default), `default` in the Requester Portal. */
  size?: 'compact' | 'default';
  /** Called with the offset of the page to load. */
  onOffsetChange: (offset: number) => void;
}

/** Position within a paged list, with Previous and Next buttons. Renders nothing for an empty list. */
export function ListPager({
  page,
  disabled = false,
  size = 'compact',
  onOffsetChange,
}: ListPagerProps) {
  const { items, total, limit, offset } = page;
  if (total === 0) {
    return null;
  }
  const end = offset + items.length;
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border px-3.5 py-2.5 font-mono text-xs text-muted-foreground tabular-nums">
      <span>
        Showing {items.length === 0 ? 0 : offset + 1}–{items.length === 0 ? 0 : end} of {total}
      </span>
      <div className="inline-flex items-center gap-1.5">
        <Button
          type="button"
          variant="outline"
          size={size}
          disabled={disabled || offset === 0}
          onClick={() => onOffsetChange(Math.max(0, offset - limit))}
        >
          <ChevronLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
          <span>Previous</span>
        </Button>
        <Button
          type="button"
          variant="outline"
          size={size}
          disabled={disabled || offset + limit >= total}
          onClick={() => onOffsetChange(offset + limit)}
        >
          <span>Next</span>
          <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        </Button>
      </div>
    </div>
  );
}
