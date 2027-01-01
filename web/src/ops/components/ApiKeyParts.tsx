import { Check, Copy } from 'lucide-react';
import { useState } from 'react';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';

/** The end of a day picked in a date input, or `null` (never) for an empty one. */
export function endOfDay(date: string): string | null {
  return date ? new Date(`${date}T23:59:59`).toISOString() : null;
}

/** A timestamp as the local date that a date input takes. */
export function toDateInput(timestamp: string | null | undefined): string {
  if (!timestamp) {
    return '';
  }
  const date = new Date(timestamp);
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** Props for {@link ExpiryField}. */
export interface ExpiryFieldProps {
  id: string;
  value: string;
  onChange: (value: string) => void;
  /** Refuse an empty date instead of taking it as never. */
  required?: boolean;
  disabled?: boolean;
}

/** Date after which a key stops working. */
export function ExpiryField({ id, value, onChange, required, disabled }: ExpiryFieldProps) {
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>{required ? 'Expires after' : 'Expires after (empty for never)'}</Label>
      <Input
        id={id}
        type="date"
        required={required}
        disabled={disabled}
        min={toDateInput(new Date().toISOString())}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
    </div>
  );
}

/** Props for {@link SecretDialog}. */
export interface SecretDialogProps {
  /** Name of the key. */
  name: string;
  secret: string;
  /** URL to send alerts to, for the key of an alert integration. */
  endpoint?: string;
  onClose: () => void;
}

/** Shows a new key, the only time it can be seen. A stray click outside does not close it. */
export function SecretDialog({ name, secret, endpoint, onClose }: SecretDialogProps) {
  const [copied, setCopied] = useState(false);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(secret);
      setCopied(true);
    } catch {
      // Without clipboard access the key can still be selected and copied by hand.
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent onInteractOutside={(event) => event.preventDefault()}>
        <DialogHeader>
          <DialogTitle>Key of {name}</DialogTitle>
          <DialogDescription>
            Copy it now and store it safely. It cannot be shown again.
          </DialogDescription>
        </DialogHeader>
        {endpoint && (
          <p className="text-sm">
            Send alerts to <code className="break-all font-mono">{endpoint}</code> with the header{' '}
            <code className="font-mono">Authorization: Bearer</code> and this key:
          </p>
        )}
        <code className="block break-all rounded-[var(--radius-control)] border border-border bg-muted/40 p-3 font-mono text-sm select-all">
          {secret}
        </code>
        <span role="status" className="sr-only">
          {copied ? 'Key copied to clipboard.' : ''}
        </span>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={() => void handleCopy()}>
            {copied ? (
              <Check className="size-4" aria-hidden="true" focusable="false" />
            ) : (
              <Copy className="size-4" aria-hidden="true" focusable="false" />
            )}
            <span>{copied ? 'Copied' : 'Copy Key'}</span>
          </Button>
          <Button type="button" onClick={onClose}>
            Done
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
