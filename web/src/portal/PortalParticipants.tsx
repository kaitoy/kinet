import { AlertCircle, UserPlus, X } from 'lucide-react';
import { type FormEvent, useEffect, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { apiFetch } from '@/shared/api';
import type { Page } from '@/shared/types';
import { getPortalErrorMessage, isAbortError } from './portalFormat';

/**
 * An email address a portal ticket is shared with. The API never says whether an account uses
 * it, so requesters cannot probe for accounts.
 */
export interface PortalParticipant {
  /** Participant ID, used to stop sharing. */
  id: string;
  /** Normalized (trimmed, lowercase) email address. */
  email: string;
  created_at: string;
}

/** Props for {@link PortalParticipants}. */
export interface PortalParticipantsProps {
  /** Identifier of the requester's own ticket. */
  ticketId: string;
}

/**
 * Owner-only card listing the email addresses a portal ticket is shared with, with add and
 * remove actions.
 */
export function PortalParticipants({ ticketId }: PortalParticipantsProps) {
  const emailInputId = useId();
  const base = `/api/v1/portal/tickets/${encodeURIComponent(ticketId)}/participants`;
  const [participants, setParticipants] = useState<PortalParticipant[]>([]);
  const [email, setEmail] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const controller = new AbortController();
    // ponytail: first 1000 participants; page the card if tickets are ever shared that widely.
    void apiFetch<Page<PortalParticipant>>(`${base}?limit=1000&offset=0`, { signal: controller.signal })
      .then((data) => setParticipants(data.items))
      .catch((err) => {
        if (!isAbortError(err)) {
          setError(getPortalErrorMessage(err, 'Unable to load participants.'));
        }
      });
    return () => controller.abort();
  }, [base]);

  const handleAdd = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmed = email.trim();
    if (!trimmed) {
      setError('Please enter an email address.');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const added = await apiFetch<PortalParticipant>(base, {
        method: 'POST',
        body: JSON.stringify({ email: trimmed }),
      });
      setParticipants((prev) => [...prev.filter((p) => p.id !== added.id), added]);
      setEmail('');
    } catch (err) {
      setError(getPortalErrorMessage(err, 'Unable to add participant.'));
    } finally {
      setBusy(false);
    }
  };

  const handleRemove = async (id: string) => {
    setBusy(true);
    setError(null);
    try {
      await apiFetch<void>(`${base}/${encodeURIComponent(id)}`, { method: 'DELETE' });
      setParticipants((prev) => prev.filter((p) => p.id !== id));
    } catch (err) {
      setError(getPortalErrorMessage(err, 'Unable to remove participant.'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card aria-labelledby="portal-participants-heading">
      <CardHeader>
        <CardTitle>
          <h3 id="portal-participants-heading" className="text-base font-semibold text-foreground">
            Shared With ({participants.length})
          </h3>
        </CardTitle>
        <CardDescription>
          Anyone signed in to the portal with one of these email addresses can view this ticket,
          its public comments, and attachments, and can reply.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {error ? (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        ) : null}
        {participants.length > 0 ? (
          <ul className="divide-y divide-border rounded-md border border-border">
            {participants.map((p) => (
              <li key={p.id} className="flex items-center justify-between gap-3 px-3 py-2">
                <span className="text-sm text-foreground">{p.email}</span>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={busy}
                  onClick={() => void handleRemove(p.id)}
                  aria-label={`Remove ${p.email}`}
                >
                  <X className="size-4" aria-hidden="true" focusable="false" />
                </Button>
              </li>
            ))}
          </ul>
        ) : null}
        <form className="flex flex-wrap items-end gap-3" onSubmit={(e) => void handleAdd(e)} noValidate>
          <div className="min-w-60 flex-1 space-y-1.5">
            <Label htmlFor={emailInputId}>Email address</Label>
            <Input
              id={emailInputId}
              type="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              placeholder="colleague@example.com"
              disabled={busy}
            />
          </div>
          <Button type="submit" variant="outline" disabled={busy}>
            <UserPlus className="size-4" aria-hidden="true" focusable="false" />
            <span>Add Participant</span>
          </Button>
        </form>
      </CardContent>
    </Card>
  );
}
