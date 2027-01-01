import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { StrictMode, useState } from 'react';
import { afterEach, describe, expect, it } from 'vitest';
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from '../alert-dialog';
import { Dialog, DialogContent, DialogDescription, DialogTitle } from '../dialog';

/** A dialog opened by setting state, as the screens do, instead of by a `DialogTrigger`. */
function Example({ alert = false, onClosed }: { alert?: boolean; onClosed?: () => void }) {
  const [open, setOpen] = useState(false);
  function handleOpenChange(next: boolean) {
    setOpen(next);
    if (!next) {
      onClosed?.();
    }
  }
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Open
      </button>
      <button type="button">Other</button>
      {alert ? (
        <AlertDialog open={open} onOpenChange={handleOpenChange}>
          <AlertDialogContent>
            <AlertDialogTitle>Title</AlertDialogTitle>
            <AlertDialogDescription>Text</AlertDialogDescription>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
          </AlertDialogContent>
        </AlertDialog>
      ) : (
        <Dialog open={open} onOpenChange={handleOpenChange}>
          <DialogContent>
            <DialogTitle>Title</DialogTitle>
            <DialogDescription>Text</DialogDescription>
            {/* Takes the focus before Radix reports that the dialog opened. */}
            <input aria-label="Name" autoFocus />
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}

function openDialog() {
  const opener = screen.getByRole('button', { name: 'Open' });
  opener.focus();
  fireEvent.click(opener);
  return opener;
}

describe('focus after closing a dialog without a trigger', () => {
  afterEach(cleanup);

  it.each([
    ['Dialog', false, 'dialog'],
    ['AlertDialog', true, 'alertdialog'],
  ])('%s returns it to the element that opened it', async (_name, alert, role) => {
    render(
      <StrictMode>
        <Example alert={alert} />
      </StrictMode>,
    );
    const opener = openDialog();
    const dialog = await screen.findByRole(role);
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole(role)).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(opener));
  });

  it('leaves it where the screen moved it', async () => {
    let other: HTMLElement | undefined;
    // Runs once the dialog is gone, but before it hands the focus back.
    render(<Example onClosed={() => queueMicrotask(() => other?.focus())} />);
    other = screen.getByRole('button', { name: 'Other' });
    openDialog();
    fireEvent.keyDown(await screen.findByRole('dialog'), { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(document.activeElement).toBe(other);
  });
});
