import { ArrowDown, ArrowUp, Pencil, Plus, Trash2 } from 'lucide-react';
import { useMemo, useState } from 'react';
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
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { RetryAlert } from '@/components/ui/retry-alert';
import { Switch } from '@/components/ui/switch';
import type {
  AutomationExecutionItem,
  AutomationRuleRequest,
  AutomationRuleResponse,
  AutomationStatus,
  CountIdleTicketsResponse,
} from '@/generated/api/types.gen';
import { type Tone, TONE_CLASSES } from '@/lib/tones';
import { WorkspaceViewHeader } from '@/shared/DesignPrimitives';
import { apiFetch } from '@/shared/api';
import { formatTimestamp } from '@/shared/formatTimestamp';
import { type PlatformColumn, PlatformTable } from '@/shared/PlatformTable';
import type { Page } from '@/shared/types';
import { useAdminRequest } from '@/shared/useAdminRequest';
import { useApiResource } from '@/shared/useApiResource';
import { useAsyncAction } from '@/shared/useAsyncAction';
import { usePlatformList } from '@/shared/usePlatformList';
import {
  EMPTY_RULE,
  describeAction,
  describeApplied,
  describeCondition,
  describeTrigger,
  draftFromRule,
  ruleFields,
  type RuleField,
  type RuleFieldSources,
} from '../automationRules';
import { EditOnly } from '../readOnly';
import { AutomationRuleForm } from './AutomationRuleForm';

const PATH = '/api/v1/automation-rules';
/** The API allows 100 rules, so this is all of them, which reordering needs. */
const ALL_RULES_PATH = `${PATH}?limit=100&s=execution_order`;

const STATUSES: Record<AutomationStatus, { label: string; tone?: Tone }> = {
  matched: { label: 'Applied', tone: 'resolved' },
  skipped: { label: 'Skipped' },
  failed: { label: 'Failed', tone: 'critical' },
};

function executionColumns(
  fields: readonly RuleField[],
): readonly PlatformColumn<AutomationExecutionItem>[] {
  return [
    {
      id: 'executed_at',
      header: 'Time',
      sortField: 'executed_at',
      noTruncate: true,
      cell: (run) => formatTimestamp(run.executed_at),
    },
    { id: 'rule', header: 'Rule', cell: (run) => run.rule_name },
    {
      id: 'ticket',
      header: 'Ticket',
      sortField: 'ticket_key',
      filterField: 'ticket_key',
      filter: { kind: 'text', placeholder: 'Filter ticket...' },
      noTruncate: true,
      className: 'font-mono text-xs',
      cell: (run) => run.ticket_key,
    },
    {
      id: 'status',
      header: 'Result',
      sortField: 'status',
      filterField: 'status',
      filter: {
        kind: 'select',
        allLabel: 'All results',
        options: Object.entries(STATUSES).map(([value, { label }]) => ({ value, label })),
      },
      noTruncate: true,
      cell: (run) => {
        const { label, tone } = STATUSES[run.status];
        return (
          <Badge variant="outline" className={tone && TONE_CLASSES[tone]}>
            {label}
          </Badge>
        );
      },
    },
    {
      id: 'details',
      header: 'Details',
      cell: (run) =>
        run.error_message ??
        run.actions_applied.map((applied) => describeApplied(fields, applied)).join('; '),
    },
  ];
}

/** A rule that waits for the admin to confirm how many tickets it will run on right away. */
interface UnconfirmedRule {
  /** ID of an existing rule. */
  id?: string;
  body: AutomationRuleRequest;
  tickets: number;
}

/** Props for {@link AutomationRulesView}. */
export interface AutomationRulesViewProps extends RuleFieldSources {
  /** Returns to the ticket list. */
  onBackToActive?: () => void;
}

/**
 * Admin screen for the rules that change tickets by themselves, and for what they did lately. Rules
 * are not synced to the workbench, so this screen reads and writes them through the admin REST API.
 */
export function AutomationRulesView({
  schema,
  operators,
  groups,
  onBackToActive,
}: AutomationRulesViewProps) {
  const list = useApiResource<Page<AutomationRuleResponse>>(ALL_RULES_PATH);
  const executions = usePlatformList<AutomationExecutionItem>(`${PATH}/executions`);
  const { run, pending: saving, error } = useAdminRequest();
  const count = useAsyncAction();
  const [unconfirmed, setUnconfirmed] = useState<UnconfirmedRule | null>(null);
  const pending = saving || count.pending;
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const fields = useMemo(
    () => ruleFields({ schema, operators, groups }),
    [schema, operators, groups],
  );
  const columns = useMemo(() => executionColumns(fields), [fields]);
  const rules = list.data?.items ?? [];

  /** Leaves open forms alone, since the change may be about another rule. */
  async function save(path: string, method: string, body?: unknown): Promise<boolean> {
    const saved = await run(path, method, body);
    // Also after a failure, which can mean that someone else has changed the rules.
    list.reload();
    return saved;
  }

  async function create(body: AutomationRuleRequest) {
    if (await save(PATH, 'POST', body)) {
      setCreating(false);
    }
  }

  async function update(id: string, body: AutomationRuleRequest) {
    if (await save(`${PATH}/${id}`, 'PUT', body)) {
      setEditingId((current) => (current === id ? null : current));
    }
  }

  function store(body: AutomationRuleRequest, id?: string) {
    return id ? update(id, body) : create(body);
  }

  /** Saves a rule, but asks first if it would run on overdue tickets right away. */
  async function submit(body: AutomationRuleRequest, id?: string) {
    if (!body.enabled || body.trigger_type !== 'status_idle') {
      await store(body, id);
      return;
    }
    let tickets = 0;
    const counted = await count.run(async () => {
      const response = await apiFetch<CountIdleTicketsResponse>(`${PATH}/count-idle`, {
        method: 'POST',
        body: JSON.stringify({ rule: body, rule_id: id ?? null }),
      });
      tickets = response.tickets;
    }, 'The overdue tickets could not be counted.');
    if (counted && tickets > 0) {
      setUnconfirmed({ id, body, tickets });
    } else if (counted) {
      await store(body, id);
    }
  }

  function move(index: number, by: -1 | 1) {
    const ids = rules.map((rule) => rule.id);
    [ids[index], ids[index + by]] = [ids[index + by], ids[index]];
    void save(`${PATH}/reorder`, 'POST', { ids });
  }

  function toggle(rule: AutomationRuleResponse, enabled: boolean) {
    const { name, description, trigger_type, idle_hours, conditions, actions, updated_at } = rule;
    void submit(
      { name, description, enabled, trigger_type, idle_hours, conditions, actions, updated_at },
      rule.id,
    );
  }

  return (
    <section className="flex min-w-0 flex-col gap-3.5" aria-label="Automation Rules">
      <Card className="gap-3 p-4">
        <WorkspaceViewHeader
          title="Automation Rules"
          count={`${rules.length} ${rules.length === 1 ? 'rule' : 'rules'}`}
          onBack={onBackToActive}
        />
        <p className="text-[0.8125rem] text-muted-foreground">
          Rules run from top to bottom, a second or two after the change that sets them off. Each
          rule sees what the ones before it changed.
        </p>
        <EditOnly>
          {creating ? (
            <AutomationRuleForm
              label="New automation rule"
              initial={EMPTY_RULE}
              {...{ schema, operators, groups, pending }}
              onCancel={() => setCreating(false)}
              onSubmit={(body) => void submit(body)}
            />
          ) : (
            <div>
              <Button type="button" size="compact" onClick={() => setCreating(true)}>
                <Plus className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                <span>New Rule</span>
              </Button>
            </div>
          )}
        </EditOnly>
      </Card>

      {(error ?? count.error) && <RetryAlert message={error ?? count.error ?? ''} />}
      {list.error && <RetryAlert size="compact" message={list.error} onRetry={list.reload} />}
      {list.data?.total === 0 && (
        <p className="px-1 text-sm text-muted-foreground">
          No automation rules yet. Create one to assign, update, or comment on tickets automatically.
        </p>
      )}

      <ol className="flex flex-col gap-3">
        {rules.map((rule, index) => (
          <li key={rule.id}>
            <Card className="gap-3 p-4" aria-label={`Rule ${rule.name}`}>
              {editingId === rule.id ? (
                <AutomationRuleForm
                  label={`Edit ${rule.name}`}
                  initial={draftFromRule(rule)}
                  {...{ schema, operators, groups, pending }}
                  onCancel={() => setEditingId(null)}
                  onSubmit={(body) => void submit(body, rule.id)}
                />
              ) : (
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <RuleSummary rule={rule} fields={fields} />
                  <EditOnly>
                    <div className="inline-flex items-center gap-2">
                      <Switch
                        aria-label={`Enable ${rule.name}`}
                        checked={rule.enabled}
                        disabled={pending}
                        onCheckedChange={(enabled) => toggle(rule, enabled)}
                      />
                      <Button
                        type="button"
                        variant="outline"
                        size="icon"
                        disabled={pending || index === 0}
                        aria-label={`Move ${rule.name} up`}
                        onClick={() => move(index, -1)}
                      >
                        <ArrowUp className="size-3.5" aria-hidden="true" focusable="false" />
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="icon"
                        disabled={pending || index === rules.length - 1}
                        aria-label={`Move ${rule.name} down`}
                        onClick={() => move(index, 1)}
                      >
                        <ArrowDown className="size-3.5" aria-hidden="true" focusable="false" />
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        aria-label={`Edit ${rule.name}`}
                        onClick={() => setEditingId(rule.id)}
                      >
                        <Pencil className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>Edit</span>
                      </Button>
                      <Button
                        type="button"
                        variant="outline"
                        size="compact"
                        disabled={pending}
                        aria-label={`Delete ${rule.name}`}
                        onClick={() => void save(`${PATH}/${rule.id}`, 'DELETE')}
                      >
                        <Trash2 className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
                        <span>Delete</span>
                      </Button>
                    </div>
                  </EditOnly>
                </div>
              )}
            </Card>
          </li>
        ))}
      </ol>

      <Card className="flex min-w-0 flex-col gap-0 overflow-hidden py-0" aria-label="Recent runs">
        <div className="flex flex-wrap items-center justify-between gap-2 p-4">
          <div className="flex flex-col gap-1">
            <h3 className="text-base font-semibold text-foreground">Recent Runs</h3>
            <p className="text-[0.8125rem] text-muted-foreground">
              Rules whose conditions matched, for the last 90 days.
            </p>
          </div>
          <Button type="button" variant="outline" onClick={executions.reload}>
            Refresh
          </Button>
        </div>
        {executions.error && (
          <div className="px-4 pb-4">
            <RetryAlert size="compact" message={executions.error} onRetry={executions.reload} />
          </div>
        )}
        <PlatformTable
          list={executions}
          columns={columns}
          caption="Recent runs"
          emptyMessage="No rule has run yet."
        />
      </Card>

      <AlertDialog
        open={unconfirmed !== null}
        onOpenChange={(open) => {
          if (!open) {
            setUnconfirmed(null);
          }
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              Run on {unconfirmed?.tickets} overdue{' '}
              {unconfirmed?.tickets === 1 ? 'ticket' : 'tickets'}?
            </AlertDialogTitle>
            <AlertDialogDescription>
              {unconfirmed?.tickets === 1 ? 'This ticket has' : 'These tickets have'} been in the
              status for long enough already. The rule “{unconfirmed?.body.name}” will run on{' '}
              {unconfirmed?.tickets === 1 ? 'it' : 'all of them'} within a few minutes. Switching it
              off later does not undo what it did.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel type="button">Cancel</AlertDialogCancel>
            <AlertDialogAction
              type="button"
              onClick={() => {
                if (unconfirmed) {
                  void store(unconfirmed.body, unconfirmed.id);
                }
              }}
            >
              Enable Rule
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}

interface RuleSummaryProps {
  rule: AutomationRuleResponse;
  fields: readonly RuleField[];
}

function RuleSummary({ rule, fields }: RuleSummaryProps) {
  const parts = [
    describeTrigger(rule),
    ...rule.conditions.map((condition) => describeCondition(fields, condition)),
  ];
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <div className="inline-flex flex-wrap items-center gap-2">
        <h3 className="text-base font-semibold text-foreground">{rule.name}</h3>
        {!rule.enabled && <Badge variant="outline">Disabled</Badge>}
      </div>
      {rule.description && (
        <p className="text-[0.8125rem] text-muted-foreground">{rule.description}</p>
      )}
      <div className="flex flex-wrap gap-1.5">
        {parts.map((part) => (
          <Badge key={part} variant="outline" className="whitespace-normal">
            {part}
          </Badge>
        ))}
      </div>
      <ul className="list-disc ps-5 text-sm text-foreground">
        {rule.actions.map((action, index) => (
          <li key={index} className="break-words">
            {describeAction(fields, action)}
          </li>
        ))}
      </ul>
    </div>
  );
}
