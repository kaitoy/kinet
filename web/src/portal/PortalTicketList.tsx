import { useEffect, useRef } from 'react';
import { AlertCircle, Inbox, Plus, RotateCcw } from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card';
import { ListPager } from '@/components/ui/list-pager';
import { Skeleton } from '@/components/ui/skeleton';
import {
  PriorityBadge,
  StatusPill,
  TicketTypeBadge,
  useDelayedPending,
} from '@/shared/DesignPrimitives';
import { DEFAULT_TICKET_SCHEMA } from '@/shared/ticketSchema';
import type { Page, TicketRecord, TicketSchemaBundle } from '@/shared/types';
import { formatTimestamp } from '@/shared/formatTimestamp';

/** Props for {@link PortalTicketList}. */
export interface PortalTicketListProps {
  /** Page of requester tickets returned by `/api/v1/portal/tickets`, or `null` before the first. */
  page: Page<TicketRecord> | null;
  /** Active portal ticket schema (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  /** Whether a ticket list request is in flight. */
  loading: boolean;
  /** Error message to show when loading fails, or `null`. */
  error: string | null;
  /** Callback invoked when the requester opens a ticket card. */
  onSelectTicket: (ticketId: string) => void;
  /** Callback invoked when the requester starts a new ticket. */
  onNewTicket: () => void;
  /** Callback invoked with the offset of the page the requester moves to. */
  onOffsetChange: (offset: number) => void;
  /** Optional retry handler rendered inside the error alert. */
  onRetry?: () => void;
  /** Signed-in requester ID; tickets requested by someone else get a "Shared with me" badge. */
  currentUserId: string;
}

/**
 * Requester Portal ticket list displaying the user's own and shared Inquiries and Service Requests
 * as tactile cards with semantic status, type, and priority pills.
 */
export function PortalTicketList({
  page,
  schema = DEFAULT_TICKET_SCHEMA,
  loading,
  error,
  onSelectTicket,
  onNewTicket,
  onOffsetChange,
  onRetry,
  currentUserId,
}: PortalTicketListProps) {
  const tickets = page?.items ?? [];
  const total = page?.total ?? 0;
  const headingRef = useRef<HTMLHeadingElement>(null);
  const shownOffset = useRef(page?.offset);
  useEffect(() => {
    // The pager is below the cards: return to the top once another page replaced them.
    if (shownOffset.current !== undefined && shownOffset.current !== page?.offset) {
      headingRef.current?.focus();
    }
    shownOffset.current = page?.offset;
  }, [page?.offset]);
  const showLoading = useDelayedPending(loading && tickets.length === 0);

  return (
    <Card aria-labelledby="portal-list-heading">
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 border-b border-border pb-5">
        <div className="flex flex-wrap items-baseline gap-3">
          <CardTitle>
            <h2
              id="portal-list-heading"
              ref={headingRef}
              tabIndex={-1}
              className="outline-none text-xl leading-[1.3] font-bold tracking-tight text-foreground"
            >
              My Tickets
            </h2>
          </CardTitle>
          <span className="font-mono text-[0.8125rem] font-medium tabular-nums text-muted-foreground">
            {total} {total === 1 ? 'ticket' : 'tickets'}
          </span>
        </div>
        <Button type="button" onClick={onNewTicket}>
          <Plus className="size-4" aria-hidden="true" focusable="false" />
          <span>New Request / Inquiry</span>
        </Button>
      </CardHeader>

      <CardContent className="space-y-4">
        {error ? (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription className="flex w-full flex-wrap items-center justify-between gap-3">
              <span>{error}</span>
              {onRetry ? (
                <Button type="button" variant="outline" onClick={onRetry}>
                  <RotateCcw className="size-4" aria-hidden="true" focusable="false" />
                  <span>Retry</span>
                </Button>
              ) : null}
            </AlertDescription>
          </Alert>
        ) : null}

        {showLoading ? (
          <div
            role="status"
            aria-busy="true"
            aria-label="Loading your tickets"
            className="space-y-3 py-2"
          >
            <span className="sr-only">Loading your tickets...</span>
            {[0, 1, 2].map((index) => (
              <div
                key={index}
                aria-hidden="true"
                className="space-y-2.5 rounded-md border border-border bg-card px-4.5 py-4"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <Skeleton className="h-5 w-16" />
                  <Skeleton className="h-5 w-20 rounded-full" />
                  <Skeleton className="h-5 w-24 rounded-full" />
                  <Skeleton className="h-5 w-16 rounded-full" />
                </div>
                <Skeleton className="h-5 w-3/5" />
                <Skeleton className="h-4 w-40" />
              </div>
            ))}
          </div>
        ) : null}

        {!loading && !error && tickets.length === 0 ? (
          <div className="flex flex-col items-center justify-center gap-3 px-4 py-10 text-center text-muted-foreground">
            <div className="flex size-11 items-center justify-center rounded-full border border-border bg-muted text-muted-foreground">
              <Inbox className="size-5" aria-hidden="true" focusable="false" />
            </div>
            <p className="max-w-md text-[0.9375rem] leading-relaxed">
              You have not submitted any inquiries or service requests yet.
            </p>
            <Button type="button" variant="outline" onClick={onNewTicket}>
              <Plus className="size-4" aria-hidden="true" focusable="false" />
              <span>Submit Your First Request / Inquiry</span>
            </Button>
          </div>
        ) : null}

        {tickets.length > 0 ? (
          <ul className="flex flex-col gap-3">
            {tickets.map((ticket) => (
              <li key={ticket.id}>
                <button
                  type="button"
                  onClick={() => onSelectTicket(ticket.id)}
                  className="flex min-h-[var(--control-height)] w-full cursor-pointer flex-col gap-2 rounded-md border border-border bg-card px-4.5 py-4 text-left transition-colors duration-[var(--motion-duration-fast)] hover:border-primary hover:bg-muted/50 focus-visible:outline-[length:var(--focus-ring-width)] focus-visible:outline-offset-2 focus-visible:outline-ring"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-[0.8125rem] font-semibold tracking-tight text-foreground tabular-nums">
                      {ticket.ticket_key}
                    </span>
                    <TicketTypeBadge ticketType={ticket.ticket_type} />
                    <StatusPill
                      schema={schema}
                      ticketType={ticket.ticket_type}
                      status={ticket.status}
                    />
                    <PriorityBadge schema={schema} priority={ticket.priority} />
                    {ticket.requester_id !== currentUserId ? (
                      <Badge variant="outline">Shared with me</Badge>
                    ) : null}
                  </div>
                  <span className="text-base leading-snug font-semibold text-foreground">
                    {ticket.title}
                  </span>
                  <time
                    dateTime={ticket.updated_at}
                    className="font-mono text-xs font-medium text-muted-foreground tabular-nums"
                  >
                    Updated {formatTimestamp(ticket.updated_at)}
                  </time>
                </button>
              </li>
            ))}
          </ul>
        ) : null}
      </CardContent>
      {page ? (
        <ListPager
          page={page}
          size="default"
          disabled={loading}
          onOffsetChange={onOffsetChange}
        />
      ) : null}
    </Card>
  );
}
