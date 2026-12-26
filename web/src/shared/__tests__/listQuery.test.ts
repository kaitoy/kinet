import { describe, expect, it } from 'vitest';
import { buildListQuery } from '../listQuery';

describe('buildListQuery', () => {
  it('builds an encoded query', () => {
    expect(
      buildListQuery({
        filters: [['title', 'like', ' a&b:50% ']],
        sort: { field: 'created_at', direction: 'desc' },
        limit: 25,
        offset: 0,
      }),
    ).toBe('q=title%3Alike%3Aa%26b%3A50%25&s=-created_at&limit=25&offset=0');
  });

  it('skips blank filters', () => {
    expect(
      buildListQuery({ filters: [['title', 'like', '  ']], sort: null, limit: 25, offset: 50 }),
    ).toBe('limit=25&offset=50');
  });
});
