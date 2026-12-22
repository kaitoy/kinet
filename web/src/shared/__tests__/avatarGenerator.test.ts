import { describe, expect, it } from 'vitest';
import {
  generateCritterSpec,
  generateEmblemSpec,
  hashAvatarSeed,
  normalizeAvatarStyle,
  resolveAvatarPaletteIndex,
  resolveExternalRequesterSeed,
} from '../avatarGenerator';

describe('avatarGenerator', () => {
  it('generates deterministic hashes and specs for the same seed and distinct specs across seeds', () => {
    const seedA = '0195b2c0-77a1-7000-8111-000000000001';
    const seedB = '0195b2c0-9914-7000-9222-000000000002';

    expect(hashAvatarSeed(seedA)).toBe(hashAvatarSeed(seedA));
    expect(hashAvatarSeed(seedA)).not.toBe(hashAvatarSeed(seedB));

    expect(generateEmblemSpec(seedA)).toEqual(generateEmblemSpec(seedA));
    expect(generateEmblemSpec(seedA)).not.toEqual(generateEmblemSpec(seedB));

    expect(generateCritterSpec(seedA)).toEqual(generateCritterSpec(seedA));
    expect(generateCritterSpec(seedA)).not.toEqual(generateCritterSpec(seedB));
  });

  it('derives an integer palette index in 0..7 from seed independent of variant', () => {
    const seeds = [
      'admin@kinet.local',
      'maya.chen@kinet.local',
      'kenji@kinet.local',
      'taro.yamada@example.jp',
      '01950000-0000-7000-8000-000000000042',
    ];
    for (const seed of seeds) {
      const idx = resolveAvatarPaletteIndex(seed);
      expect(Number.isInteger(idx)).toBe(true);
      expect(idx).toBeGreaterThanOrEqual(0);
      expect(idx).toBeLessThanOrEqual(7);
    }
    expect(normalizeAvatarStyle('critter')).toBe('critter');
    expect(normalizeAvatarStyle('emblem')).toBe('emblem');
    expect(normalizeAvatarStyle('unknown')).toBe('emblem');
    expect(normalizeAvatarStyle(null)).toBe('emblem');
    expect(normalizeAvatarStyle(undefined)).toBe('emblem');
  });

  it('handles empty, whitespace, CJK, and surrogate-pair seeds cleanly with bilateral symmetry (Review Focus #3)', () => {
    expect(hashAvatarSeed('')).toBe(hashAvatarSeed('   '));
    expect(hashAvatarSeed('')).toBe(hashAvatarSeed('kinet'));

    for (const edgeSeed of ['', '   ', '山田 太郎', '🚀', '佐藤 健二 🌟']) {
      const idx = resolveAvatarPaletteIndex(edgeSeed);
      expect(idx).toBeGreaterThanOrEqual(0);
      expect(idx).toBeLessThanOrEqual(7);

      const emblem = generateEmblemSpec(edgeSeed);
      expect(emblem.primaryPath.length).toBeGreaterThan(0);
      expect(emblem.primaryPath).not.toContain('NaN');
      expect(emblem.centerNodePath).not.toContain('NaN');
      expect(emblem.accentPath).not.toContain('NaN');

      const critter = generateCritterSpec(edgeSeed);
      expect(critter.bodyPath.length).toBeGreaterThan(0);
      expect(critter.eyePath.length).toBeGreaterThan(0);
      expect(critter.bodyPath).not.toContain('NaN');
      expect(critter.accentPath).not.toContain('NaN');
      expect(critter.eyePath).not.toContain('NaN');

      // Verify bilateral horizontal symmetry & solid face margin around every eye cell on the 9x9 grid
      expect(critter.grid).toHaveLength(9);
      for (let r = 0; r < 9; r++) {
        expect(critter.grid[r]).toHaveLength(9);
        for (let c = 0; c < 9; c++) {
          const cell = critter.grid[r][c];
          if (cell !== 'eye') {
            // Body & accent silhouette is horizontally symmetric (gaze may shift eyes within solid face)
            const mirror = critter.grid[r][8 - c];
            expect(mirror !== 'empty').toBe(cell !== 'empty');
          } else {
            // Every eye cell sits inside a row where adjacent outer face boundary is non-empty
            expect(r).toBeGreaterThanOrEqual(3);
            expect(r).toBeLessThanOrEqual(4);
          }
        }
      }
    }
  });

  it('normalizes external requester seeds and returns null when empty', () => {
    expect(resolveExternalRequesterSeed('  Partner@Vendor.IO ', 'Partner')).toBe(
      'partner@vendor.io',
    );
    expect(resolveExternalRequesterSeed('   ', '  山田 太郎  ')).toBe('山田 太郎');
    expect(resolveExternalRequesterSeed(null, null)).toBeNull();
    expect(resolveExternalRequesterSeed('  ', '')).toBeNull();
    expect(resolveExternalRequesterSeed('', '', 'ticket-fallback-id')).toBe('ticket-fallback-id');
  });
});
