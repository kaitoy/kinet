import { AlertCircle, Ban, Check, Copy, Plus, RefreshCw } from 'lucide-react';
import { type FormEvent, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button, buttonVariants } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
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
import { ListPager } from '@/components/ui/list-pager';
import { RetryAlert } from '@/components/ui/retry-alert';
import type {
  ApiKeyAuditLogItem,
  ApiKeyResponse,
  ApiKeyScope,
  ApiKeySecretResponse,
} from '@/generated/api/types.gen';
import { TONE_CLASSES } from '@/lib/tones';
import { apiFetch } from '@/shared/api';
import { WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { useAsyncAction } from '@/shared/useAsyncAction';
import { usePlatformList } from '@/shared/usePlatformList';
import { EditOnly } from '../readOnly';

const KEYS_PATH = '/api/v1/api-keys';

/** What admins can allow a key, with an explanation of each scope. */
const KEY_SCOPES: readonly { scope: ApiKeyScope; description: string }[] = [
  { scope: 'tickets:read', description: 'Search and read tickets, comments, and history' },
  { scope: 'tickets:write', description: 'Create, update, reopen, and comment on tickets' },
];

/** Props for {@link IntegrationsView}. */
export interface IntegrationsViewProps {
  /** Returns to the ticket list. */
  onBackToActive?: () => void;
}

/** The end of a day picked in a date input, or `null` (never) for an empty one. */
function endOfDay(date: string): string | null {
  return date ? new Date(`${date}T23:59:59`).toISOString() : null;
}

/** A timestamp as the local date that a date input takes. */
function toDateInput(timestamp: string | null | undefined): string {
  if (!timestamp) {
    return '';
  }
  const date = new Date(timestamp);
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function isExpired(key: ApiKeyResponse): boolean {
  return Boolean(key.expires_at && Date.parse(key.expires_at) <= Date.now());
}

/**
 * Admin screen for the API keys with which scripts and monitoring tools call kinet: create, rotate,
 * and revoke them, and see who did.
 */
export function IntegrationsView({ onBackToActive }: IntegrationsViewProps) {
  const keys = usePlatformList<ApiKeyResponse>(KEYS_PATH);
  const history = usePlatformList<ApiKeyAuditLogItem>(`${KEYS_PATH}/audit-logs`);
  const { run, pending, error } = useAsyncAction();
  const [issued, setIssued] = useState<ApiKeySecretResponse | null>(null);
  const [rotating, setRotating] = useState<ApiKeyResponse | null>(null);
  const [revoking, setRevoking] = useState<ApiKeyResponse | null>(null);
  const total = keys.data?.total ?? 0;

  /** Sends a change and reloads the lists; resolves whether it succeeded. */
  async function save(path: string, body?: unknown): Promise<boolean> {
    const saved = await run(async () => {
      const result = await apiFetch<ApiKeySecretResponse | ApiKeyResponse>(path, {
        method: 'POST',
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      if ('secret' in result) {
        setIssued(result);
      }
    }, 'The change could not be saved.');
    if (saved) {
      keys.reload();
      history.reload();
    }
    return saved;
  }

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="API Keys & Alert Integrations">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="API Keys & Alert Integrations"
          count={`${total} ${total === 1 ? 'key' : 'keys'}`}
          onBack={onBackToActive}
        />
        <p className="text-[0.8125rem] text-muted-foreground">
          Scripts and monitoring tools use an API key instead of signing in. What a key does is
          recorded under its name.
        </p>
        <EditOnly>
          <NewKeyForm pending={pending} onCreate={(body) => save(KEYS_PATH, body)} />
        </EditOnly>
      </Card>

      {error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {keys.error && <RetryAlert size="compact" message={keys.error} onRetry={keys.reload} />}
      {keys.data && total === 0 && (
        <p className="px-1 text-sm text-muted-foreground">No API keys yet.</p>
      )}

      <ul className="flex flex-col gap-3">
        {keys.data?.items.map((key) => (
          <li key={key.id}>
            <Card className="gap-2 p-4" aria-label={`API key ${key.name}`}>
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="flex min-w-0 flex-col gap-1.5">
                  <div className="inline-flex flex-wrap items-center gap-2">
                    <h3 className="text-base font-semibold text-foreground">{key.name}</h3>
                    <span className="font-mono text-xs text-muted-foreground">
                      {key.key_prefix}…
                    </span>
                    {key.revoked_at ? (
                      <Badge variant="outline">Revoked</Badge>
                    ) : isExpired(key) ? (
                      <Badge variant="outline" className={TONE_CLASSES.waiting}>
                        Expired
                      </Badge>
                    ) : null}
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {key.scopes.map((scope) => (
                      <Badge key={scope} variant="outline" className="font-mono">
                        {scope}
                      </Badge>
                    ))}
                  </div>
                  <p className="text-[0.8125rem] text-muted-foreground">
                    Created {formatTimestamp(key.created_at)} by {key.created_by_name}
                    {' · '}
                    {key.expires_at ? `Expires ${formatTimestamp(key.expires_at)}` : 'Never expires'}
                    {' · '}
                    {key.last_used_at
                      ? `Last used ${formatTimestamp(key.last_used_at)}`
                      : 'Never used'}
                  </p>
                </div>
                {!key.revoked_at && (
                  <EditOnly>
                    <div className="inline-flex gap-2">
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        disabled={pending}
                        aria-label={`Rotate ${key.name}`}
                        onClick={() => setRotating(key)}
                      >
                        <RefreshCw className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>Rotate</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        disabled={pending}
                        aria-label={`Revoke ${key.name}`}
                        onClick={() => setRevoking(key)}
                      >
                        <Ban className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>Revoke</span>
                      </Button>
                    </div>
                  </EditOnly>
                )}
              </div>
            </Card>
          </li>
        ))}
      </ul>
      {keys.data && <ListPager page={keys.data} onOffsetChange={keys.setOffset} />}

      <Card className="gap-2 p-4" aria-label="API key history">
        <h3 className="text-base font-semibold text-foreground">History</h3>
        {history.error && (
          <RetryAlert size="compact" message={history.error} onRetry={history.reload} />
        )}
        {history.data?.total === 0 && (
          <p className="text-[0.8125rem] text-muted-foreground">Nothing has happened yet.</p>
        )}
        <ul className="flex flex-col gap-1 text-[0.8125rem]">
          {history.data?.items.map((entry) => (
            <li key={entry.id}>
              <span className="text-muted-foreground">{formatTimestamp(entry.created_at)}</span>{' '}
              {entry.actor_display_name} {entry.action}{' '}
              <strong className="font-semibold">{entry.api_key_name}</strong>
            </li>
          ))}
        </ul>
        {history.data && <ListPager page={history.data} onOffsetChange={history.setOffset} />}
      </Card>

      {rotating && (
        <RotateKeyDialog
          apiKey={rotating}
          pending={pending}
          onCancel={() => setRotating(null)}
          onRotate={async (body) => {
            await save(`${KEYS_PATH}/${rotating.id}/rotate`, body);
            setRotating(null);
          }}
        />
      )}
      {revoking && (
        <AlertDialog open onOpenChange={(open) => !open && setRevoking(null)}>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>Revoke {revoking.name}?</AlertDialogTitle>
              <AlertDialogDescription>
                Everything that uses this key stops working at once. This cannot be undone.
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>Cancel</AlertDialogCancel>
              <AlertDialogAction
                className={buttonVariants({ variant: 'destructive' })}
                onClick={() => void save(`${KEYS_PATH}/${revoking.id}/revoke`)}
              >
                Revoke
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
      )}
      {issued && <SecretDialog issued={issued} onClose={() => setIssued(null)} />}
    </section>
  );
}

interface NewKeyFormProps {
  pending: boolean;
  onCreate: (body: unknown) => Promise<boolean>;
}

function NewKeyForm({ pending, onCreate }: NewKeyFormProps) {
  const id = useId();
  const [name, setName] = useState('');
  const [scopes, setScopes] = useState<readonly ApiKeyScope[]>([]);
  const [expiry, setExpiry] = useState('');

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (await onCreate({ name, scopes, expires_at: endOfDay(expiry) })) {
      setName('');
      setScopes([]);
      setExpiry('');
    }
  }

  return (
    <form
      aria-label="New API key"
      className="flex flex-col gap-3"
      onSubmit={(event) => void handleSubmit(event)}
    >
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-[2fr_1fr]">
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-name`}>Name</Label>
          <Input
            id={`${id}-name`}
            required
            maxLength={200}
            placeholder="e.g. deploy script"
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </div>
        <ExpiryField id={`${id}-expiry`} value={expiry} onChange={setExpiry} />
      </div>
      <fieldset className="flex flex-col gap-1.5">
        <legend className="mb-1 text-sm font-medium">Scopes</legend>
        {KEY_SCOPES.map(({ scope, description }) => (
          <div key={scope} className="flex items-center gap-2">
            <Checkbox
              id={`${id}-${scope}`}
              checked={scopes.includes(scope)}
              onCheckedChange={(checked) =>
                setScopes(
                  checked === true ? [...scopes, scope] : scopes.filter((other) => other !== scope),
                )
              }
            />
            <Label htmlFor={`${id}-${scope}`} className="font-normal">
              <span className="font-mono text-xs">{scope}</span>
              <span className="text-muted-foreground">{description}</span>
            </Label>
          </div>
        ))}
      </fieldset>
      <div>
        <Button type="submit" size="compact" disabled={pending || scopes.length === 0}>
          <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
          <span>Create Key</span>
        </Button>
      </div>
    </form>
  );
}

interface ExpiryFieldProps {
  id: string;
  value: string;
  onChange: (value: string) => void;
}

function ExpiryField({ id, value, onChange }: ExpiryFieldProps) {
  return (
    <div className="flex flex-col gap-1">
      <Label htmlFor={id}>Expires after (empty for never)</Label>
      <Input
        id={id}
        type="date"
        min={toDateInput(new Date().toISOString())}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
    </div>
  );
}

interface RotateKeyDialogProps {
  apiKey: ApiKeyResponse;
  pending: boolean;
  onCancel: () => void;
  onRotate: (body: unknown) => Promise<void>;
}

function RotateKeyDialog({ apiKey, pending, onCancel, onRotate }: RotateKeyDialogProps) {
  const id = useId();
  const initial = isExpired(apiKey) ? '' : toDateInput(apiKey.expires_at);
  const [expiry, setExpiry] = useState(initial);
  const keepsExpiry = expiry === initial && !isExpired(apiKey);

  return (
    <Dialog open onOpenChange={(open) => !open && onCancel()}>
      <DialogContent>
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            void onRotate(keepsExpiry ? {} : { expires_at: endOfDay(expiry) });
          }}
        >
          <DialogHeader>
            <DialogTitle>Rotate {apiKey.name}</DialogTitle>
            <DialogDescription>
              You get a new key, and the current one stops working at once.
            </DialogDescription>
          </DialogHeader>
          <ExpiryField id={`${id}-expiry`} value={expiry} onChange={setExpiry} />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onCancel}>
              Cancel
            </Button>
            <Button type="submit" disabled={pending}>
              Rotate Key
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

interface SecretDialogProps {
  issued: ApiKeySecretResponse;
  onClose: () => void;
}

/** Shows a new key, the only time it can be seen. A stray click outside does not close it. */
function SecretDialog({ issued, onClose }: SecretDialogProps) {
  const [copied, setCopied] = useState(false);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(issued.secret);
      setCopied(true);
    } catch {
      // Without clipboard access the key can still be selected and copied by hand.
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent onInteractOutside={(event) => event.preventDefault()}>
        <DialogHeader>
          <DialogTitle>Key of {issued.api_key.name}</DialogTitle>
          <DialogDescription>
            Copy it now and store it safely. It cannot be shown again.
          </DialogDescription>
        </DialogHeader>
        <code className="block break-all rounded-[var(--radius-control)] border border-border bg-muted/40 p-3 font-mono text-sm select-all">
          {issued.secret}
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
