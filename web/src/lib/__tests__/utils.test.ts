import { describe, expect, it } from 'vitest';
import { cn as cnFromAlias } from '@/lib/utils';
import { SELECT_EMPTY_VALUE, cn, fromSelectValue, toSelectValue } from '../utils';

describe('utils', () => {
  it('resolves the @/* path alias to src/*', () => {
    expect(cnFromAlias).toBe(cn);
  });

  it('merges Tailwind classes with later conflicting utilities winning', () => {
    expect(cn('px-2 py-1 text-sm', 'px-4', false && 'hidden', undefined, null)).toBe(
      'py-1 text-sm px-4',
    );
    expect(cn(['text-muted-foreground', { 'text-foreground': true }])).toBe('text-foreground');
  });

  it('round-trips empty strings through SELECT_EMPTY_VALUE without leaking the sentinel', () => {
    expect(SELECT_EMPTY_VALUE).toBe('__empty__');
    expect(SELECT_EMPTY_VALUE).not.toBe('');
    expect(toSelectValue('')).toBe(SELECT_EMPTY_VALUE);
    expect(fromSelectValue(SELECT_EMPTY_VALUE)).toBe('');
    expect(toSelectValue('urgent')).toBe('urgent');
    expect(fromSelectValue('urgent')).toBe('urgent');
    expect(fromSelectValue('')).toBe('');
  });
});
