import { type RefObject, useEffect, useRef } from 'react';

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

const NESTED_POPOVER_ATTR = 'data-kinet-popover';

const SIBLING_OVERLAY_SELECTOR = [
  `[${NESTED_POPOVER_ATTR}]`,
  '[data-slot="select-content"]',
  '[data-radix-popper-content-wrapper]',
  '[role="listbox"]',
].join(', ');

/** Options for {@link useDialogA11y}. */
export interface UseDialogA11yOptions {
  /** Whether the dialog panel is currently open. */
  open: boolean;
  /** Callback invoked when the panel should close (Escape or outside pointerdown). */
  onClose: () => void;
  /** DOM `id` of the panel root element. */
  panelId: string;
  /** Trigger element that opens the panel; pointerdowns on it do not count as outside. */
  anchorRef?: RefObject<HTMLElement | null>;
  /** Whether the panel root is currently mounted in the DOM. Defaults to `true`. */
  ready?: boolean;
  /** Whether to close on outside `pointerdown` events. Defaults to `true`. */
  closeOnOutsideClick?: boolean;
}

/**
 * Shared accessibility wiring for anchored `role="dialog"` popover panels:
 * moves focus into the panel on open, traps `Tab` navigation, closes on `Escape`
 * and outside pointerdowns (ignoring clicks inside nested Radix/sibling popovers),
 * and restores focus to the trigger on close.
 */
export function useDialogA11y({
  open,
  onClose,
  panelId,
  anchorRef,
  ready = true,
  closeOnOutsideClick = true,
}: UseDialogA11yOptions): void {
  const restoreFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open || !ready) {
      return;
    }
    const panel = document.getElementById(panelId);
    restoreFocusRef.current = document.activeElement as HTMLElement | null;
    const focusable = panel?.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR);
    (focusable?.[0] ?? panel)?.focus();

    return () => {
      const anchor = restoreFocusRef.current;
      queueMicrotask(() => {
        const current = document.getElementById(panelId);
        const active = document.activeElement;
        const nothingElseClaimedFocus =
          active === null || active === document.body || Boolean(current?.contains(active));
        if (nothingElseClaimedFocus) {
          anchor?.focus();
        }
      });
    };
  }, [open, ready, panelId]);

  useEffect(() => {
    if (!open || !ready) {
      return;
    }
    const panel = document.getElementById(panelId);
    panel?.setAttribute(NESTED_POPOVER_ATTR, 'true');
    return () => {
      document.getElementById(panelId)?.removeAttribute(NESTED_POPOVER_ATTR);
    };
  }, [open, ready, panelId]);

  useEffect(() => {
    if (!open) {
      return;
    }

    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        // Ignore Escape if a nested Radix listbox/select is open so Radix handles it first.
        const openNestedListbox = document.querySelector(
          '[data-slot="select-content"][data-state="open"], [role="listbox"]:not([hidden])',
        );
        if (openNestedListbox) {
          return;
        }
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key !== 'Tab') {
        return;
      }
      const current = document.getElementById(panelId);
      if (!current) {
        return;
      }
      const items = current.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR);
      const first = items[0] ?? current;
      const last = items[items.length - 1] ?? current;
      if (event.shiftKey) {
        if (document.activeElement === first || document.activeElement === current) {
          event.preventDefault();
          last.focus();
        }
      } else if (document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    }

    function handlePointerDown(event: PointerEvent) {
      const target = event.target as Node | null;
      if (!target) {
        return;
      }
      if (anchorRef?.current?.contains(target)) {
        return;
      }
      if (document.getElementById(panelId)?.contains(target)) {
        return;
      }
      const targetEl = target instanceof Element ? target : target.parentElement;
      const nestedOverlay = targetEl?.closest(SIBLING_OVERLAY_SELECTOR);
      if (nestedOverlay && !(anchorRef?.current && nestedOverlay.contains(anchorRef.current))) {
        return;
      }
      onClose();
    }

    window.addEventListener('keydown', handleKeyDown);
    if (closeOnOutsideClick) {
      window.addEventListener('pointerdown', handlePointerDown);
    }
    return () => {
      window.removeEventListener('keydown', handleKeyDown);
      if (closeOnOutsideClick) {
        window.removeEventListener('pointerdown', handlePointerDown);
      }
    };
  }, [open, onClose, anchorRef, panelId, closeOnOutsideClick]);
}
