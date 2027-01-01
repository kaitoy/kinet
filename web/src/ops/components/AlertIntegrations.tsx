import { AlertCircle, Pencil, Plus, Trash2 } from 'lucide-react';
import { type FormEvent, useId, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { ListPager } from '@/components/ui/list-pager';
import { RetryAlert } from '@/components/ui/retry-alert';
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import type {
  AlertIntegrationResponse,
  AlertIntegrationSecretResponse,
  AlertLogItem,
  AlertOutcome,
  AlertSource,
  ResolveAction,
} from '@/generated/api/types.gen';
import { type Tone, TONE_CLASSES } from '@/lib/tones';
import { apiFetch } from '@/shared/api';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { formatStatusLabel, getDetailFields, getPriorityOptions, getStatusOptions } from '@/shared/ticketSchema';
import type { TicketSchemaBundle } from '@/shared/types';
import { useAsyncAction } from '@/shared/useAsyncAction';
import { usePlatformList } from '@/shared/usePlatformList';
import { EditOnly } from '../readOnly';
import { ExpiryField, SecretDialog, endOfDay } from './ApiKeyParts';
import { OptionSelect, toOptions } from './OptionSelect';
import { ALERT_SOURCE_LABELS } from './TicketAlert';

const INTEGRATIONS_PATH = '/api/v1/alert-integrations';
const INGEST_PATH = '/api/v1/integrations/alerts';
const SAVE_FAILED = 'The change could not be saved.';

const SOURCE_OPTIONS = Object.entries(ALERT_SOURCE_LABELS).map(([value, label]) => ({
  value,
  label,
}));

const RESOLVE_OPTIONS: readonly { value: ResolveAction; label: string }[] = [
  { value: 'comment', label: 'Add an internal comment' },
  { value: 'transition', label: 'Change the status' },
  { value: 'none', label: 'Do nothing' },
];

const OUTCOMES: Record<AlertOutcome, { label: string; tone?: Tone }> = {
  created: { label: 'Ticket opened', tone: 'info' },
  updated: { label: 'Comment added', tone: 'accent' },
  repeated: { label: 'Repeated' },
  resolved: { label: 'Resolved', tone: 'resolved' },
  ignored: { label: 'No open ticket' },
  failed: { label: 'Failed', tone: 'critical' },
};
const OUTCOME_OPTIONS = Object.entries(OUTCOMES).map(([value, { label }]) => ({ value, label }));

/** Props for {@link AlertIntegrations}. */
export interface AlertIntegrationsProps {
  /** Ticket fields, for the choices of priority, severity, and status. */
  schema: TicketSchemaBundle;
}

/**
 * The integrations through which monitoring tools open Incidents: create and configure them, and see
 * what became of recent alerts.
 */
export function AlertIntegrations({ schema }: AlertIntegrationsProps) {
  const id = useId();
  const integrations = usePlatformList<AlertIntegrationResponse>(INTEGRATIONS_PATH);
  const logs = usePlatformList<AlertLogItem>(`${INTEGRATIONS_PATH}/logs`);
  const { run, pending, error } = useAsyncAction();
  const [issued, setIssued] = useState<AlertIntegrationSecretResponse | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);

  async function create(body: unknown): Promise<boolean> {
    const created = await run(async () => {
      setIssued(
        await apiFetch<AlertIntegrationSecretResponse>(INTEGRATIONS_PATH, {
          method: 'POST',
          body: JSON.stringify(body),
        }),
      );
    }, SAVE_FAILED);
    if (created) {
      integrations.reload();
    }
    return created;
  }

  async function save(integrationId: string, body: unknown) {
    const saved = await run(
      () =>
        apiFetch(`${INTEGRATIONS_PATH}/${integrationId}`, {
          method: 'PATCH',
          body: JSON.stringify(body),
        }),
      SAVE_FAILED,
    );
    if (saved) {
      setEditingId(null);
      integrations.reload();
    }
  }

  function describeResolve({ on_resolve, resolve_status }: AlertIntegrationResponse): string {
    return on_resolve === 'transition' && resolve_status
      ? `When resolved: change the status to ${formatStatusLabel(schema, 'incident', resolve_status)}`
      : on_resolve === 'none'
        ? 'When resolved: do nothing'
        : 'When resolved: add an internal comment';
  }

  return (
    <div className="flex min-w-0 flex-col gap-3.5">
      <Card className="gap-3 p-4">
        <p className="text-[0.8125rem] text-muted-foreground">
          Monitoring tools open an Incident for each alert. While it is open, the same alert does not
          open another one. Each integration has its own API key, which you can rotate and revoke
          under API Keys.
        </p>
        <EditOnly>
          <NewIntegrationForm pending={pending} onCreate={create} />
        </EditOnly>
      </Card>

      {error && (
        <Alert variant="destructive" className="items-center">
          <AlertCircle aria-hidden="true" focusable="false" />
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {integrations.error && (
        <RetryAlert size="compact" message={integrations.error} onRetry={integrations.reload} />
      )}
      {integrations.data?.total === 0 && (
        <p className="px-1 text-sm text-muted-foreground">No alert integrations yet.</p>
      )}

      <ul className="flex flex-col gap-3">
        {integrations.data?.items.map((integration) => (
          <li key={integration.id}>
            <Card className="gap-3 p-4" aria-label={`Integration ${integration.name}`}>
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="flex min-w-0 flex-col gap-1">
                  <div className="inline-flex flex-wrap items-center gap-2">
                    <h3 className="text-base font-semibold text-foreground">{integration.name}</h3>
                    <Badge variant="outline">{ALERT_SOURCE_LABELS[integration.source]}</Badge>
                    {integration.revoked_at && <Badge variant="outline">Key revoked</Badge>}
                  </div>
                  <p className="text-[0.8125rem] text-muted-foreground">
                    Key {integration.key_prefix}… · {describeResolve(integration)}
                  </p>
                </div>
                {!integration.revoked_at && editingId !== integration.id && (
                  <EditOnly>
                    <Button
                      type="button"
                      variant="outline"
                      size="compact"
                      aria-label={`Edit ${integration.name}`}
                      onClick={() => setEditingId(integration.id)}
                    >
                      <Pencil className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                      <span>Edit</span>
                    </Button>
                  </EditOnly>
                )}
              </div>
              {editingId === integration.id && (
                <SettingsForm
                  integration={integration}
                  schema={schema}
                  pending={pending}
                  onCancel={() => setEditingId(null)}
                  onSave={(body) => void save(integration.id, body)}
                />
              )}
            </Card>
          </li>
        ))}
      </ul>
      {integrations.data && (
        <ListPager page={integrations.data} onOffsetChange={integrations.setOffset} />
      )}

      <Card className="gap-3 p-4" aria-label="Recent alerts">
        <div className="flex flex-wrap items-end justify-between gap-2">
          <h3 className="text-base font-semibold text-foreground">Recent Alerts</h3>
          <div className="inline-flex items-end gap-2">
            <OptionSelect
              id={`${id}-outcome`}
              label="Result"
              emptyLabel="All"
              value={logs.filters.outcome ?? ''}
              options={OUTCOME_OPTIONS}
              onChange={(value) => logs.setFilter('outcome', 'eq', value)}
            />
            <Button type="button" variant="outline" onClick={logs.reload}>
              Refresh
            </Button>
          </div>
        </div>
        {logs.error && <RetryAlert size="compact" message={logs.error} onRetry={logs.reload} />}
        {logs.data?.total === 0 ? (
          <p className="text-[0.8125rem] text-muted-foreground">
            {logs.filtered ? 'No alerts with this result.' : 'No alerts received yet.'}
          </p>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Received</TableHead>
                <TableHead>Integration</TableHead>
                <TableHead>Result</TableHead>
                <TableHead>Ticket</TableHead>
                <TableHead>Fingerprint</TableHead>
                <TableHead>Error</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {logs.data?.items.map((log) => {
                const { label, tone } = OUTCOMES[log.outcome];
                return (
                  <TableRow key={log.id}>
                    <TableCell>{formatTimestamp(log.created_at)}</TableCell>
                    <TableCell>{log.integration_name}</TableCell>
                    <TableCell>
                      <Badge variant="outline" className={tone && TONE_CLASSES[tone]}>
                        {label}
                      </Badge>
                    </TableCell>
                    <TableCell className="font-mono text-xs">{log.ticket_key ?? '—'}</TableCell>
                    <TableCell className="max-w-48 font-mono text-xs break-all whitespace-normal">
                      {log.fingerprint ?? '—'}
                    </TableCell>
                    <TableCell className="whitespace-normal">{log.error ?? ''}</TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        )}
        {logs.data && <ListPager page={logs.data} onOffsetChange={logs.setOffset} />}
      </Card>

      {issued && (
        <SecretDialog
          name={issued.integration.name}
          secret={issued.secret}
          endpoint={`${window.location.origin}${INGEST_PATH}`}
          onClose={() => setIssued(null)}
        />
      )}
    </div>
  );
}

interface NewIntegrationFormProps {
  pending: boolean;
  onCreate: (body: unknown) => Promise<boolean>;
}

function NewIntegrationForm({ pending, onCreate }: NewIntegrationFormProps) {
  const id = useId();
  const [name, setName] = useState('');
  const [source, setSource] = useState<AlertSource>('alertmanager');
  const [expiry, setExpiry] = useState('');

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (await onCreate({ name, source, expires_at: endOfDay(expiry) })) {
      setName('');
      setExpiry('');
    }
  }

  return (
    <form
      aria-label="New alert integration"
      className="grid grid-cols-1 items-end gap-2 sm:grid-cols-[2fr_1fr_1fr_auto]"
      onSubmit={(event) => void handleSubmit(event)}
    >
      <div className="flex flex-col gap-1">
        <Label htmlFor={`${id}-name`}>Name</Label>
        <Input
          id={`${id}-name`}
          required
          maxLength={200}
          placeholder="e.g. Production Prometheus"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </div>
      <OptionSelect
        id={`${id}-source`}
        label="Monitoring tool"
        value={source}
        options={SOURCE_OPTIONS}
        onChange={(value) => setSource(value as AlertSource)}
      />
      <ExpiryField id={`${id}-expiry`} value={expiry} onChange={setExpiry} />
      <Button type="submit" disabled={pending}>
        <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span>Create</span>
      </Button>
    </form>
  );
}

interface SettingsFormProps {
  integration: AlertIntegrationResponse;
  schema: TicketSchemaBundle;
  pending: boolean;
  onCancel: () => void;
  onSave: (body: unknown) => void;
}

/** Row of the severity map being edited; `''` stands for not mapped. */
interface SeverityRow {
  /** Identity of the row while its name is being typed. */
  key: number;
  name: string;
  priority: string;
  severity: string;
}

function SettingsForm({ integration, schema, pending, onCancel, onSave }: SettingsFormProps) {
  const id = useId();
  const [onResolve, setOnResolve] = useState(integration.on_resolve);
  const [status, setStatus] = useState(integration.resolve_status ?? '');
  const [rows, setRows] = useState<readonly SeverityRow[]>(() =>
    Object.entries(integration.severity_map).map(([name, mapping], key) => ({
      key,
      name,
      priority: mapping.priority ?? '',
      severity: mapping.severity ?? '',
    })),
  );
  const priorities = toOptions(getPriorityOptions(schema));
  const severities = toOptions(
    getDetailFields(schema, 'incident').find((field) => field.field_key === 'severity')?.options ??
      [],
  );
  const change = (key: number, part: Partial<SeverityRow>) =>
    setRows(rows.map((row) => (row.key === key ? { ...row, ...part } : row)));

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    onSave({
      on_resolve: onResolve,
      ...(onResolve === 'transition' && { resolve_status: status }),
      severity_map: Object.fromEntries(
        rows.map((row) => [
          row.name,
          { priority: row.priority || null, severity: row.severity || null },
        ]),
      ),
    });
  }

  return (
    <form
      aria-label={`Edit ${integration.name}`}
      className="flex flex-col gap-4 border-t border-border pt-3"
      onSubmit={handleSubmit}
    >
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <OptionSelect
          id={`${id}-resolve`}
          label="When an alert is resolved"
          value={onResolve}
          options={RESOLVE_OPTIONS}
          onChange={(value) => setOnResolve(value as ResolveAction)}
        />
        {onResolve === 'transition' && (
          <OptionSelect
            id={`${id}-status`}
            label="New status"
            value={status}
            options={toOptions(getStatusOptions(schema, 'incident'))}
            onChange={setStatus}
          />
        )}
      </div>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-medium">Severities</legend>
        <p className="text-[0.8125rem] text-muted-foreground">
          Priority and severity of the Incident for each severity the tool reports. Others get the
          default priority and no severity.
        </p>
        {rows.map((row) => (
          <div
            key={row.key}
            role="group"
            aria-label={`Severity ${row.name || 'new'}`}
            className="grid grid-cols-1 items-end gap-2 sm:grid-cols-[1fr_1fr_1fr_auto]"
          >
            <div className="flex flex-col gap-1">
              <Label htmlFor={`${id}-${row.key}-name`}>Reported severity</Label>
              <Input
                id={`${id}-${row.key}-name`}
                required
                maxLength={100}
                value={row.name}
                onChange={(event) => change(row.key, { name: event.target.value })}
              />
            </div>
            <OptionSelect
              id={`${id}-${row.key}-priority`}
              label="Priority"
              emptyLabel="Default"
              value={row.priority}
              options={priorities}
              onChange={(priority) => change(row.key, { priority })}
            />
            <OptionSelect
              id={`${id}-${row.key}-severity`}
              label="Severity"
              emptyLabel="Not set"
              value={row.severity}
              options={severities}
              onChange={(severity) => change(row.key, { severity })}
            />
            <Button
              type="button"
              variant="outline"
              size="icon"
              aria-label={`Remove severity ${row.name || 'new'}`}
              onClick={() => setRows(rows.filter((other) => other.key !== row.key))}
            >
              <Trash2 className="size-3.5" aria-hidden="true" focusable="false" />
            </Button>
          </div>
        ))}
        <div>
          <Button
            type="button"
            variant="outline"
            size="compact"
            onClick={() =>
              setRows([
                ...rows,
                {
                  key: Math.max(-1, ...rows.map((row) => row.key)) + 1,
                  name: '',
                  priority: '',
                  severity: '',
                },
              ])
            }
          >
            <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>Add Severity</span>
          </Button>
        </div>
      </fieldset>
      <div className="flex gap-2">
        <Button
          type="submit"
          size="compact"
          disabled={pending || (onResolve === 'transition' && !status)}
        >
          Save
        </Button>
        <Button type="button" variant="outline" size="compact" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}
