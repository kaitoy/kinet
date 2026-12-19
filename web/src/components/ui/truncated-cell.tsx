import { type ReactNode, useEffect, useRef, useState } from 'react';
import { Tooltip, TooltipContent, TooltipTrigger } from './tooltip';

/** Props for {@link TruncatedCell}. */
export interface TruncatedCellProps {
  /** Cell content rendered on a single line; full text is shown in a tooltip when clipped. */
  children: ReactNode;
  /** Optional class names merged onto the truncating text span. */
  className?: string;
}

/**
 * Renders table-cell content on a single line with an ellipsis and reveals the
 * full text in a Radix {@link Tooltip} only when the element actually overflows.
 *
 * Per single-line-overflow accessibility guidance, the tooltip's text is marked
 * `aria-hidden="true"` because the full untruncated string already remains in
 * the DOM for screen readers, copy-paste, and find-in-page.
 */
export function TruncatedCell({ children, className }: TruncatedCellProps) {
  const ref = useRef<HTMLSpanElement | null>(null);
  const [overflowing, setOverflowing] = useState(false);
  const [text, setText] = useState('');

  useEffect(() => {
    const el = ref.current;
    if (!el) {
      return;
    }
    const measure = () => {
      setOverflowing(el.scrollWidth > el.clientWidth);
      setText((el.textContent ?? '').trim());
    };
    measure();
    if (typeof ResizeObserver === 'undefined') {
      return;
    }
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [children]);

  const content = (
    <span ref={ref} className={className ? `block truncate ${className}` : 'block truncate'}>
      {children}
    </span>
  );

  if (!overflowing || !text) {
    return content;
  }

  return (
    <Tooltip>
      <TooltipTrigger asChild>{content}</TooltipTrigger>
      <TooltipContent>
        <span aria-hidden="true">{text}</span>
      </TooltipContent>
    </Tooltip>
  );
}
