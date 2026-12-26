import type { Page } from './types';

/** Rows per page of the paged lists. */
export const LIST_PAGE_SIZE = 25;

/** Offset of the last page when `page` lies past the end of a list that shrank, else `null`. */
export function lastPageOffset({ items, total, limit, offset }: Page<unknown>): number | null {
  return items.length === 0 && total > 0 && offset > 0
    ? Math.floor((total - 1) / limit) * limit
    : null;
}

/** Operator of a list filter; the API decides which ones a field supports. */
export type FilterOp = 'eq' | 'ne' | 'lt' | 'lte' | 'gt' | 'gte' | 'like' | 'in';

/** One `field:op:value` filter of a list endpoint. */
export type ListFilter = readonly [field: string, op: FilterOp, value: string];

/** Options of {@link buildListQuery}. */
export interface ListQueryOptions {
  /** Filters that must all match. Blank ones are left out. */
  filters?: readonly ListFilter[];
  sort?: { field: string; direction: 'asc' | 'desc' } | null;
  limit: number;
  offset: number;
}

/** Builds the query string that every list endpoint of the API takes, without the leading `?`. */
export function buildListQuery({ filters = [], sort, limit, offset }: ListQueryOptions): string {
  const params = new URLSearchParams();
  for (const [field, op, value] of filters) {
    const trimmed = value.trim();
    if (trimmed) {
      params.append('q', `${field}:${op}:${trimmed}`);
    }
  }
  if (sort) {
    params.set('s', `${sort.direction === 'desc' ? '-' : ''}${sort.field}`);
  }
  params.set('limit', String(limit));
  params.set('offset', String(offset));
  return params.toString();
}
