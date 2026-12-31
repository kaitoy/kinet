import { Plug } from 'lucide-react';
import { type JSX, useId } from 'react';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { RetryAlert } from '@/components/ui/retry-alert';
import { Skeleton } from '@/components/ui/skeleton';
import { apiFetch } from './api';
import { formatTimestamp } from './formatTimestamp';
import { buildListQuery } from './listQuery';
import type { OauthConnection, Page } from './types';
import { useAsyncAction } from './useAsyncAction';
import { useApiResource } from './useApiResource';

const CONNECTIONS_PATH = '/api/v1/oauth/connections';
// ponytail: shows the 100 most recently used apps; add a pager if anyone connects more.
const QUERY = buildListQuery({ limit: 100, offset: 0 });

/** AI apps that may act as the signed-in user, each with a button that disconnects it. */
export function ConnectedAppsCard(): JSX.Element {
  const headingId = useId();
  const { data, error, reload } = useApiResource<Page<OauthConnection>>(
    `${CONNECTIONS_PATH}?${QUERY}`,
  );
  const { run, pending, error: disconnectError } = useAsyncAction();

  async function disconnect(id: string) {
    await run(
      () => apiFetch<void>(`${CONNECTIONS_PATH}/${id}`, { method: 'DELETE' }),
      'Unable to disconnect the app.',
    );
    // Also after a failure: the app may be gone already.
    reload();
  }

  return (
    <Card className="gap-4 py-5" aria-labelledby={headingId}>
      <CardHeader className="gap-1 px-5 py-0">
        <CardTitle className="flex items-center gap-2">
          <Plug className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" focusable="false" />
          <h3 id={headingId} className="text-base font-semibold text-foreground">
            Connected apps
          </h3>
        </CardTitle>
        <CardDescription>
          AI apps that can work with tickets as you. Changing your password disconnects them all.
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-col gap-3 px-5 py-0">
        {disconnectError && <RetryAlert message={disconnectError} />}
        {error ? (
          <RetryAlert message={error} onRetry={reload} />
        ) : !data ? (
          <Skeleton className="h-12 w-full" />
        ) : data.items.length === 0 ? (
          <p className="text-sm text-muted-foreground">No apps are connected.</p>
        ) : (
          <ul className="divide-y divide-border">
            {data.items.map((app) => (
              <li key={app.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
                <div className="min-w-0">
                  <p className="truncate text-sm font-semibold text-foreground">
                    {app.client_name}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    Connected {formatTimestamp(app.created_at)} · Last used{' '}
                    {formatTimestamp(app.last_used_at)}
                  </p>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={pending}
                  aria-label={`Disconnect ${app.client_name}, connected ${formatTimestamp(app.created_at)}`}
                  onClick={() => void disconnect(app.id)}
                >
                  Disconnect
                </Button>
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}
