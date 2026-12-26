import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse, pageOf } from '@/test-utils/apiResponse';
import { type GrowingListOptions, useGrowingList } from '../useGrowingList';

interface Row {
  id: string;
  created_at: string;
}

/** Row `n`, created `n` seconds after the others began. */
const row = (n: number): Row => ({
  id: `r${n}`,
  created_at: new Date(Date.UTC(2026, 0, 1) + n * 1000).toISOString(),
});
const rows = (from: number, to: number) =>
  Array.from({ length: to - from + 1 }, (_, i) => row(from + i));
const ids = (list: Row[]) => list.map((item) => item.id);

describe('useGrowingList', () => {
  /** Rows on the server, oldest first. */
  let server: Row[];
  let failing: boolean;
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    if (failing) {
      return jsonResponse({ code: 'internal', message: 'Boom' }, 500);
    }
    const params = new URL(String(input), 'http://localhost').searchParams;
    const offset = Number(params.get('offset') ?? 0);
    const sorted = params.get('s') === '-created_at' ? [...server].reverse() : server;
    return jsonResponse(pageOf(sorted.slice(offset, offset + 25), server.length, offset));
  });

  beforeEach(() => {
    failing = false;
    fetchMock.mockClear();
    vi.stubGlobal('fetch', fetchMock);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  async function renderList(options: GrowingListOptions<Row> = {}) {
    const view = renderHook((props: GrowingListOptions<Row>) => useGrowingList<Row>('/x', props), {
      initialProps: options,
    });
    await waitFor(() => expect(view.result.current.loading).toBe(false));
    const loadMore = async () => {
      act(() => view.result.current.loadMore());
      await waitFor(() => expect(view.result.current.loading).toBe(false));
    };
    return { ...view, loadMore };
  }

  it.each([false, true])('shows every remaining row after deletions (newestFirst: %s)', async (newestFirst) => {
    server = rows(1, 60);
    const { result, loadMore } = await renderList({ newestFirst });
    const removed = newestFirst ? ['r58', 'r59'] : ['r2', 'r3'];
    server = server.filter((item) => !removed.includes(item.id));
    await loadMore();
    await loadMore();
    await loadMore();
    expect(ids(result.current.items)).toEqual(ids(rows(1, 60)));
    expect(result.current.hasMore).toBe(false);
  });

  it('stops offering more when the unloaded rows were deleted', async () => {
    server = rows(1, 26);
    const { result, loadMore } = await renderList();
    server = rows(1, 24);
    await loadMore();
    expect(result.current.hasMore).toBe(false);
  });

  it('retries the first page from the start after a row was appended', async () => {
    server = rows(1, 5);
    failing = true;
    const { result, loadMore } = await renderList();
    expect(result.current.error).toBe('Boom');
    server = rows(1, 6);
    act(() => result.current.append(row(6)));
    failing = false;
    await loadMore();
    expect(ids(result.current.items)).toEqual(ids(rows(1, 6)));
    expect(result.current.total).toBe(6);
    expect(result.current.hasMore).toBe(false);
  });

  it('keeps an appended row after older rows that load later', async () => {
    server = rows(1, 30);
    const { result, loadMore } = await renderList();
    server = rows(1, 31);
    act(() => result.current.append(row(31)));
    await loadMore();
    expect(ids(result.current.items)).toEqual(ids(rows(1, 31)));
    expect(result.current.hasMore).toBe(false);
  });

  it('ignores an appended row that a page already brought', async () => {
    server = rows(1, 3);
    const { result } = await renderList();
    act(() => result.current.append(row(3)));
    expect(ids(result.current.items)).toEqual(['r1', 'r2', 'r3']);
    expect(result.current.total).toBe(3);
  });

  it('counts a row appended to an empty list', async () => {
    server = [];
    const { result } = await renderList();
    act(() => result.current.append(row(1)));
    expect(result.current.total).toBe(1);
    expect(result.current.hasMore).toBe(false);
  });

  it('starts over when reloadKey changes', async () => {
    server = rows(1, 2);
    const { result, rerender } = await renderList({ reloadKey: 0 });
    server = rows(2, 3);
    rerender({ reloadKey: 1 });
    await waitFor(() => expect(ids(result.current.items)).toEqual(['r2', 'r3']));
  });
});
