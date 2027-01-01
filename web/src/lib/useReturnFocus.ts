import { useState } from 'react';

/**
 * Returns an `onCloseAutoFocus` handler for a dialog that moves the focus back to the element that
 * had it when the dialog opened. Radix does this only for dialogs opened by their trigger, while
 * most screens open theirs by setting state.
 *
 * Call it in a component that mounts each time the dialog opens. It leaves the focus alone if the
 * screen has already moved it, or if that element is gone.
 */
export function useReturnFocus(
  onCloseAutoFocus?: (event: Event) => void,
): (event: Event) => void {
  // Read while rendering, because a field with `autoFocus` takes the focus before any effect runs.
  const [opener] = useState(() => document.activeElement);

  return (event) => {
    onCloseAutoFocus?.(event);
    if (
      !event.defaultPrevented &&
      opener instanceof HTMLElement &&
      opener.isConnected &&
      document.activeElement === document.body
    ) {
      event.preventDefault();
      opener.focus();
    }
  };
}
