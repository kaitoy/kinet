import { type RefObject, useCallback, useEffect, useState } from 'react';

const DEFAULT_GAP = 6;
const DEFAULT_EDGE_PADDING = 8;
const DEFAULT_MIN_HEIGHT = 160;
const MIN_VISIBLE_HEIGHT = 120;

/** Options for {@link useAnchoredPanel}. */
export interface UseAnchoredPanelOptions {
  /** Whether the panel is currently open; nothing is measured while closed. */
  open: boolean;
  /** The trigger element the panel positions itself against. */
  anchorRef: RefObject<HTMLElement | null>;
  /**
   * Preferred panel width in pixels, or `'anchor'` to match the trigger's own
   * measured width.
   */
  width: number | 'anchor';
  /** Minimum width applied when `width` is `'anchor'`. Defaults to `0`. */
  minWidth?: number;
  /**
   * Horizontal alignment relative to the trigger (`'start'` aligns left edges;
   * `'end'` aligns right edges). Defaults to `'start'`.
   */
  align?: 'start' | 'end';
  /** Distance in pixels between the trigger and the panel. Defaults to `6`. */
  gap?: number;
  /** Minimum breathing room kept against every viewport edge. Defaults to `8`. */
  edgePadding?: number;
  /** Minimum height below the trigger before flipping above. Defaults to `160`. */
  minHeight?: number;
  /** Optional cap on `maxHeight` so short panels do not stretch across tall viewports. */
  preferredMaxHeight?: number;
}

/** Computed viewport (`position: fixed`) coordinates for a portaled anchored panel. */
export interface AnchoredPanelPosition {
  /** Offset from the viewport's top edge when placed below the trigger. */
  top?: number;
  /** Offset from the viewport's bottom edge when flipped above the trigger. */
  bottom?: number;
  /** Offset from the viewport's left edge. */
  left: number;
  /** Clamped rendered width in pixels. */
  width: number;
  /** Maximum available height in pixels on the chosen side. */
  maxHeight: number;
  /** Chosen vertical placement side. */
  placement: 'bottom' | 'top';
}

/**
 * Computes viewport-clamped `position: fixed` coordinates for a portaled panel
 * anchored to `anchorRef`, flipping vertically when space below is insufficient
 * and recomputing on capture-phase scroll and window resize events.
 */
export function useAnchoredPanel({
  open,
  anchorRef,
  width,
  minWidth = 0,
  align = 'start',
  gap = DEFAULT_GAP,
  edgePadding = DEFAULT_EDGE_PADDING,
  minHeight = DEFAULT_MIN_HEIGHT,
  preferredMaxHeight,
}: UseAnchoredPanelOptions): AnchoredPanelPosition | null {
  const [position, setPosition] = useState<AnchoredPanelPosition | null>(null);

  const compute = useCallback((): AnchoredPanelPosition | null => {
    const anchor = anchorRef.current;
    if (!anchor) {
      return null;
    }
    const rect = anchor.getBoundingClientRect();
    const viewportWidth = window.innerWidth;
    const viewportHeight = window.innerHeight;

    const available = Math.max(0, viewportWidth - edgePadding * 2);
    const panelWidth =
      width === 'anchor'
        ? Math.max(minWidth, Math.min(rect.width, available))
        : Math.min(width, available);

    const preferredLeft = align === 'end' ? rect.right - panelWidth : rect.left;
    const left = Math.max(
      edgePadding,
      Math.min(preferredLeft, viewportWidth - panelWidth - edgePadding),
    );

    const roomBelow = viewportHeight - rect.bottom - gap - edgePadding;
    const roomAbove = rect.top - gap - edgePadding;
    const placement: 'bottom' | 'top' =
      roomBelow < minHeight && roomAbove > roomBelow ? 'top' : 'bottom';

    const room = placement === 'bottom' ? roomBelow : roomAbove;
    const maxHeight = Math.max(
      MIN_VISIBLE_HEIGHT,
      preferredMaxHeight === undefined ? room : Math.min(room, preferredMaxHeight),
    );

    return placement === 'bottom'
      ? { top: rect.bottom + gap, left, width: panelWidth, maxHeight, placement }
      : {
          bottom: viewportHeight - rect.top + gap,
          left,
          width: panelWidth,
          maxHeight,
          placement,
        };
  }, [anchorRef, width, minWidth, align, gap, edgePadding, minHeight, preferredMaxHeight]);

  useEffect(() => {
    if (!open) {
      setPosition(null);
      return;
    }
    setPosition(compute());
    const reposition = () => setPosition(compute());
    window.addEventListener('scroll', reposition, true);
    window.addEventListener('resize', reposition);
    return () => {
      window.removeEventListener('scroll', reposition, true);
      window.removeEventListener('resize', reposition);
    };
  }, [open, compute]);

  return position;
}
