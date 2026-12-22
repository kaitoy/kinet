import type { AvatarStyle } from './types';

/** Index of one of the 8 CSS avatar palettes (`--avatar-{n}-*` in `styles.css`). */
export type AvatarPaletteIndex = 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7;

/** One cell of the 9x9 Kinetic Critter grid. */
export type CritterCell = 'empty' | 'body' | 'accent' | 'eye';

/** Geometry of a Kinet Emblem avatar on the 64x64 canvas. */
export interface EmblemSpec {
  /** Clockwise rotation in degrees applied around the canvas center. */
  rotation: 0 | 90 | 180 | 270;
  /** Stroked structural chevron/anchor/frame path (stroke width 5.5). */
  primaryPath: string;
  /** Filled center node path. */
  centerNodePath: string;
  /** Filled peripheral pip path (may be empty). */
  accentPath: string;
}

/** Geometry of a Kinetic Critter avatar on the 64x64 canvas. */
export interface CritterSpec {
  /** Underlying bilateral-symmetric 9x9 cell grid (row-major). */
  grid: CritterCell[][];
  /** Merged horizontal-run path of primary body cells. */
  bodyPath: string;
  /** Merged horizontal-run path of secondary accent cells (may be empty). */
  accentPath: string;
  /** Merged horizontal-run path of eye cells. */
  eyePath: string;
}

const FALLBACK_SEED = 'kinet';
const GRID_SIZE = 9;
const GRID_ORIGIN = 9.5;
const GRID_CELL = 5;

function normalizeSeed(seed: string | null | undefined): string {
  const trimmed = (seed ?? '').trim();
  return trimmed || FALLBACK_SEED;
}

/** Map any raw value to a supported {@link AvatarStyle}, defaulting to `'emblem'`. */
export function normalizeAvatarStyle(raw: string | null | undefined): AvatarStyle {
  return raw === 'critter' ? 'critter' : 'emblem';
}

/** Deterministic 32-bit FNV-1a hash of a trimmed seed (empty seeds hash as `'kinet'`). */
export function hashAvatarSeed(seed: string): number {
  const normalized = normalizeSeed(seed);
  let hash = 0x811c9dc5;
  for (let i = 0; i < normalized.length; i++) {
    hash ^= normalized.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

/** Signature palette index derived from the seed alone, so it never changes across variants. */
export function resolveAvatarPaletteIndex(seed: string): AvatarPaletteIndex {
  return (hashAvatarSeed(seed) % 8) as AvatarPaletteIndex;
}

/**
 * Seed for an unregistered external requester: normalized email, else trimmed name, else
 * `fallbackId`. Returns `null` when nothing identifies the requester.
 */
export function resolveExternalRequesterSeed(
  email?: string | null,
  name?: string | null,
  fallbackId?: string,
): string | null {
  const normalizedEmail = email?.trim().toLowerCase();
  if (normalizedEmail) {
    return normalizedEmail;
  }
  const trimmedName = name?.trim();
  if (trimmedName) {
    return trimmedName;
  }
  return fallbackId?.trim() || null;
}

/** Mulberry32 PRNG returning unsigned 32-bit integers. */
function createRng(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return (t ^ (t >>> 14)) >>> 0;
  };
}

function pick<T>(rng: () => number, items: readonly T[]): T {
  return items[rng() % items.length];
}

// All coordinates stay inside [8..56] (strokes included) so no <clipPath> is needed
// against the rx=14 squircle, and stay symmetric about (32, 32) so rotation keeps bounds.
const EMBLEM_STRUCTURES = [
  'M16 24L32 12L48 24M16 40L32 52L48 40',
  'M20 14V50M46 15L30 32L46 49',
  'M32 12L52 32L32 52L12 32Z',
  'M14 20L26 32L14 44M50 20L38 32L50 44',
  'M18 14H46Q50 14 50 18V46Q50 50 46 50H18Q14 50 14 46V18Q14 14 18 14Z',
  'M32 12V52M16 22H48M20 44L32 52L44 44',
  'M32 12L49 22V42L32 52L15 42V22Z',
  'M18 18L32 30L46 18M18 34L32 46L46 34',
] as const;

const EMBLEM_CENTER_NODES = [
  'M32 25L39 32L32 39L25 32Z',
  'M32 25A7 7 0 1 1 32 39A7 7 0 1 1 32 25Z',
  'M26 26H38V38H26Z',
  'M32 24L40 38H24Z',
  'M29 24H35V29H40V35H35V40H29V35H24V29H29Z',
  'M32 25L38 28.5V35.5L32 39L26 35.5V28.5Z',
] as const;

const EMBLEM_ACCENTS = [
  'M12 10h6v6h-6ZM46 10h6v6h-6Z',
  'M12 48h6v6h-6ZM46 48h6v6h-6Z',
  'M8.5 29h5v6h-5ZM50.5 29h5v6h-5Z',
  '',
] as const;

const EMBLEM_ROTATIONS = [0, 90, 180, 270] as const;

/** Deterministic Kinet Emblem geometry (8 structures x 4 rotations x 6 nodes x 4 accents). */
export function generateEmblemSpec(seed: string): EmblemSpec {
  const rng = createRng(hashAvatarSeed(`${normalizeSeed(seed)}:emblem`));
  return {
    primaryPath: pick(rng, EMBLEM_STRUCTURES),
    rotation: pick(rng, EMBLEM_ROTATIONS),
    centerNodePath: pick(rng, EMBLEM_CENTER_NODES),
    accentPath: pick(rng, EMBLEM_ACCENTS),
  };
}

function gridLayerToPath(grid: CritterCell[][], layer: CritterCell): string {
  let d = '';
  for (let r = 0; r < grid.length; r++) {
    let c = 0;
    while (c < GRID_SIZE) {
      if (grid[r][c] !== layer) {
        c++;
        continue;
      }
      let end = c + 1;
      while (end < GRID_SIZE && grid[r][end] === layer) {
        end++;
      }
      const x = GRID_ORIGIN + c * GRID_CELL;
      const y = GRID_ORIGIN + r * GRID_CELL;
      d += `M${x} ${y}h${(end - c) * GRID_CELL}v${GRID_CELL}h-${(end - c) * GRID_CELL}Z`;
      c = end;
    }
  }
  return d;
}

/**
 * Deterministic bilateral-symmetric 9x9 Kinetic Critter geometry. Eyes always sit on a solid
 * face block (rows 3..5) so they keep contrast against the primary body.
 */
export function generateCritterSpec(seed: string): CritterSpec {
  const rng = createRng(hashAvatarSeed(`${normalizeSeed(seed)}:critter`));
  const grid: CritterCell[][] = Array.from({ length: GRID_SIZE }, () =>
    Array<CritterCell>(GRID_SIZE).fill('empty'),
  );
  const setSym = (r: number, c: number, cell: CritterCell) => {
    grid[r][c] = cell;
    grid[r][GRID_SIZE - 1 - c] = cell;
  };

  // Torso: half-width 3 (7 cells) or 2 (5 cells), rows 2..6, optional top chamfer.
  const halfWidth = rng() % 2 === 0 ? 3 : 2;
  const chamfer = rng() % 3 === 0;
  for (let r = 2; r <= 6; r++) {
    for (let dc = 0; dc <= halfWidth; dc++) {
      if (r === 2 && chamfer && dc === halfWidth) {
        continue;
      }
      setSym(r, 4 - dc, 'body');
    }
  }

  // Headgear: flat crown, ears/horns, antennae, or dome crest.
  const edgeCol = 4 - halfWidth;
  switch (rng() % 4) {
    case 0: {
      const crown = rng() % 3;
      if (crown === 1) {
        setSym(1, 2, 'body');
      } else if (crown === 2) {
        setSym(1, 3, 'accent');
      }
      break;
    }
    case 1:
      setSym(1, edgeCol, 'body');
      if (rng() % 2 === 0) {
        setSym(0, edgeCol, 'accent');
      }
      break;
    case 2:
      if (rng() % 2 === 0) {
        grid[1][4] = 'body';
        grid[0][4] = 'accent';
      } else {
        setSym(1, 2, 'body');
        setSym(0, 1, 'accent');
      }
      break;
    default:
      setSym(1, 3, 'body');
      grid[1][4] = 'body';
      break;
  }

  // Arms / pincers just outside the torso.
  const armCol = edgeCol - 1;
  switch (rng() % 4) {
    case 0:
      setSym(4, armCol, 'body');
      setSym(3, armCol, 'body');
      break;
    case 1:
      setSym(4, armCol, 'body');
      setSym(5, armCol, 'body');
      break;
    case 2:
      setSym(3, armCol, 'body');
      setSym(2, armCol, 'body');
      break;
    default:
      setSym(5, armCol, 'body');
      break;
  }

  // Legs / tentacles.
  switch (rng() % 4) {
    case 0:
      setSym(7, 1 + (3 - halfWidth), 'body');
      setSym(7, 3, 'body');
      break;
    case 1:
      setSym(7, 2, 'body');
      setSym(8, 2, 'body');
      break;
    case 2:
      setSym(7, 2, 'body');
      grid[7][4] = 'body';
      break;
    default:
      setSym(7, 2, 'body');
      setSym(7, 3, 'body');
      break;
  }

  // Secondary markings: cheeks or belly band.
  const marking = rng() % 3;

  // Solid face block behind the eyes.
  for (let r = 3; r <= 5; r++) {
    for (let c = edgeCol; c <= 4 + halfWidth; c++) {
      grid[r][c] = 'body';
    }
  }
  if (marking === 0) {
    setSym(5, edgeCol, 'accent');
  } else if (marking === 1) {
    grid[6][4] = 'accent';
    setSym(6, 3, 'accent');
  }

  // Eyes: 1x2 vertical bars or 1x1 squares, wide-set or with a subtle gaze shift.
  const tall = rng() % 3 !== 1;
  const wide = halfWidth === 3 && rng() % 3 === 0;
  const gaze = !wide && halfWidth === 3 ? (rng() % 3) - 1 : 0;
  const span = wide ? 2 : 1;
  for (const col of [4 - span + gaze, 4 + span + gaze]) {
    grid[3][col] = 'eye';
    if (tall) {
      grid[4][col] = 'eye';
    }
  }

  return {
    grid,
    bodyPath: gridLayerToPath(grid, 'body'),
    accentPath: gridLayerToPath(grid, 'accent'),
    eyePath: gridLayerToPath(grid, 'eye'),
  };
}
