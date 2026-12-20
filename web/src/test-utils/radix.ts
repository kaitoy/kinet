import { fireEvent, screen, within } from '@testing-library/react';

/**
 * Opens the Radix Select labelled `label` (searched within `container` when given) and picks `option`.
 */
export function selectRadixOption(
  label: RegExp | string,
  option: RegExp | string,
  container?: HTMLElement,
): void {
  const scope = container ? within(container) : screen;
  fireEvent.click(scope.getByRole('combobox', { name: label }));
  fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: option }));
}
