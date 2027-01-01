import { BellRing, ExternalLink } from 'lucide-react';
import type { TicketExternalRef } from '@/generated/api/types.gen';
import { formatTimestamp } from '@/shared/formatTimestamp';

/** Display names of the tools that send alerts. */
export const ALERT_SOURCE_LABELS: Record<TicketExternalRef['source'], string> = {
  alertmanager: 'Prometheus Alertmanager',
  grafana: 'Grafana',
  datadog: 'Datadog',
  generic: 'Generic JSON',
};

/** Props for {@link TicketAlert}. */
export interface TicketAlertProps {
  alert: TicketExternalRef;
}

/** The monitoring alert that opened an Incident. */
export function TicketAlert({ alert }: TicketAlertProps) {
  const facts: [label: string, value: string][] = [
    ['Fingerprint', alert.fingerprint],
    ['Severity', alert.severity ?? '—'],
    ['Occurrences', String(alert.occurrence_count)],
    ['Last fired', formatTimestamp(alert.last_fired_at)],
    ['Resolved', alert.resolved_at ? formatTimestamp(alert.resolved_at) : 'Not yet'],
  ];
  return (
    <section
      aria-label="Alert"
      className="flex flex-col gap-1.5 rounded-[var(--radius-control)] border border-border bg-muted/40 p-3 text-[0.8125rem]"
    >
      <div className="inline-flex flex-wrap items-center gap-1.5 font-semibold">
        <BellRing className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
        <span>
          Alert from {alert.integration_name} ({ALERT_SOURCE_LABELS[alert.source]})
        </span>
        {alert.url && (
          <a
            href={alert.url}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 font-medium text-primary underline-offset-2 hover:underline"
          >
            Open alert
            <ExternalLink className="size-3" aria-hidden="true" focusable="false" />
          </a>
        )}
      </div>
      <dl className="m-0 flex flex-wrap gap-x-5 gap-y-2">
        {facts.map(([label, value]) => (
          <div key={label}>
            <dt className="text-[0.78125rem] font-semibold text-muted-foreground">{label}</dt>
            <dd className="m-0 font-mono text-xs break-all">{value}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}
