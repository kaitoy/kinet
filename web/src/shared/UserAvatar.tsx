import { useMemo } from 'react';
import { cn } from '@/lib/utils';
import {
  generateCritterSpec,
  generateEmblemSpec,
  normalizeAvatarStyle,
  resolveAvatarPaletteIndex,
} from './avatarGenerator';
import type { AvatarStyle } from './types';

/** Props for {@link UserAvatar}. */
export interface UserAvatarProps {
  /** Deterministic seed (prefer `user.id`, falling back to normalized email or display name). */
  seed: string;
  /** Visual style (`'emblem'` default or `'critter'`). */
  variant?: AvatarStyle | null;
  /** Square pixel size (`18` table cell, `22` header, `24` rows/comments, `28` portal comments, `36`–`40` previews). */
  size?: number;
  /** Accessible name when shown standalone; omit when the avatar sits beside a visible name. */
  label?: string;
  /** Extra class names for layout placement. */
  className?: string;
}

/**
 * Deterministic seed-based user avatar rendered as a flat, opaque inline SVG squircle
 * (`rx=14` on a `64x64` canvas, no `<clipPath>`), colored by `--avatar-{n}-*` theme tokens.
 */
export function UserAvatar({ seed, variant, size = 24, label, className }: UserAvatarProps) {
  const style = normalizeAvatarStyle(variant);
  const palette = resolveAvatarPaletteIndex(seed);
  const token = (part: 'bg' | 'border' | 'primary' | 'secondary' | 'eye') =>
    `var(--avatar-${palette}-${part})`;

  const motif = useMemo(() => {
    if (style === 'critter') {
      const spec = generateCritterSpec(seed);
      return (
        <>
          <path d={spec.bodyPath} fill={`var(--avatar-${palette}-primary)`} />
          {spec.accentPath ? (
            <path d={spec.accentPath} fill={`var(--avatar-${palette}-secondary)`} />
          ) : null}
          <path d={spec.eyePath} fill={`var(--avatar-${palette}-eye)`} />
        </>
      );
    }
    const spec = generateEmblemSpec(seed);
    return (
      <g transform={spec.rotation ? `rotate(${spec.rotation} 32 32)` : undefined}>
        <path
          d={spec.primaryPath}
          fill="none"
          stroke={`var(--avatar-${palette}-primary)`}
          strokeWidth={5.5}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path d={spec.centerNodePath} fill={`var(--avatar-${palette}-secondary)`} />
        {spec.accentPath ? (
          <path d={spec.accentPath} fill={`var(--avatar-${palette}-primary)`} />
        ) : null}
      </g>
    );
  }, [seed, style, palette]);

  const a11y = label
    ? { role: 'img' as const, 'aria-label': label }
    : { 'aria-hidden': true as const, focusable: 'false' as const };

  return (
    <svg
      viewBox="0 0 64 64"
      width={size}
      height={size}
      className={cn('kinet-avatar shrink-0', className)}
      data-avatar-variant={style}
      data-avatar-palette={palette}
      {...a11y}
    >
      <rect width="64" height="64" rx="14" fill={token('bg')} />
      {motif}
      <rect
        className="kinet-avatar-frame"
        x="0.75"
        y="0.75"
        width="62.5"
        height="62.5"
        rx="13.5"
        fill="none"
        stroke={token('border')}
        strokeWidth="1.5"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}
