import { act, cleanup, render, renderHook, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DataTable } from '../../components/ui/data-table';
import { TicketList } from '../components/TicketList';
import { useActiveTickets, type TicketListFilters } from '../sync/queries';

/** Matching tickets in the fake local database. */
let matching = 0;
/** While set, list queries keep returning this many rows, like a query that is still running. */
let staleRows: number | null = null;
let lastLimit = 0;
const cache = new Map<number, { id: string; ticket_type: string }[]>();

function fakeRows(count: number) {
  if (!cache.has(count)) {
    cache.set(
      count,
      Array.from({ length: count }, (_, i) => ({ id: `t${i}`, ticket_type: 'incident' })),
    );
  }
  return cache.get(count)!;
}

vi.mock('@powersync/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@powersync/react')>()),
  useQuery: (sql: string) => {
    if (sql.includes('COUNT(*)')) {
      return { data: [{ idx: 0, count: matching }], isLoading: false };
    }
    lastLimit = Number(/LIMIT (\d+)$/.exec(sql)![1]);
    return {
      data: fakeRows(staleRows ?? Math.min(matching, lastLimit)),
      isLoading: false,
      fetchReason: staleRows === null ? undefined : 'settings-changed',
    };
  },
}));

beforeEach(() => {
  matching = 0;
  staleRows = null;
});
afterEach(cleanup);

describe('useActiveTickets paging', () => {
  function renderList(initial: TicketListFilters = {}) {
    return renderHook((filters: TicketListFilters) => useActiveTickets(filters), {
      initialProps: initial,
    });
  }

  it('reports the real total and loads every row, doubling the limit each step', () => {
    matching = 5400;
    const { result } = renderList();
    expect(result.current.tickets).toHaveLength(1000);
    expect(result.current.total).toBe(5400);

    for (let i = 0; i < 8; i += 1) {
      act(() => result.current.loadMore());
    }
    expect(result.current.tickets).toHaveLength(5400);
    // Calls after the last row do not raise the limit further.
    expect(lastLimit).toBe(8000);
  });

  it('ignores loadMore while the previous step is still loading', () => {
    matching = 5000;
    const { result } = renderList();
    staleRows = 1000;
    act(() => result.current.loadMore());
    act(() => result.current.loadMore());
    expect(lastLimit).toBe(2000);
  });

  it('ignores loadMore while a changed sort still shows 1,000 rows of the old one', () => {
    matching = 5000;
    const { result, rerender } = renderList();
    staleRows = 1000;
    rerender({ sort: { field: 'title', direction: 'asc' } });
    act(() => result.current.loadMore());
    expect(lastLimit).toBe(1000);
    staleRows = null;
    rerender({ sort: { field: 'title', direction: 'asc' } });
    act(() => result.current.loadMore());
    expect(lastLimit).toBe(2000);
  });

  it('starts over at 1,000 rows when filters or sort change, also when they change back', () => {
    matching = 5000;
    const { result, rerender } = renderList();
    act(() => result.current.loadMore());
    expect(lastLimit).toBe(2000);
    rerender({});
    expect(lastLimit).toBe(2000);
    rerender({ sort: { field: 'title', direction: 'asc' } });
    expect(lastLimit).toBe(1000);
    rerender({});
    expect(lastLimit).toBe(1000);
  });
});

describe('paged ticket table', () => {
  const columns = [{ id: 'id', header: 'ID', cell: (row: { id: string }) => row.id }];

  it('calls onEndReached only when the last rendered row is near the end', () => {
    const onEndReached = vi.fn();
    const table = (count: number) => (
      <DataTable
        columns={columns}
        rows={fakeRows(count)}
        caption="Rows"
        getRowKey={(row) => row.id}
        virtualize
        totalRows={1400}
        onEndReached={onEndReached}
      />
    );
    const { rerender } = render(table(1000));
    expect(onEndReached).not.toHaveBeenCalled();
    expect(screen.getByRole('table').getAttribute('aria-rowcount')).toBe('1401');
    rerender(table(100));
    expect(onEndReached).toHaveBeenCalledTimes(1);
  });

  it('shows the total instead of the loaded row count in the header', () => {
    render(
      <TicketList
        tickets={[]}
        totalCount={1400}
        selectedTicketId={null}
        onSelectTicket={vi.fn()}
        filters={{}}
        onFiltersChange={vi.fn()}
        operators={[]}
        usersById={new Map()}
      />,
    );
    expect(screen.getByText('1400 tickets')).toBeTruthy();
  });
});
