import { useMemo } from 'react';
import { cn } from '@/lib/utils';
import { useAvatarImageUrl } from './avatarCache';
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
  /** Visual style (`'emblem'` default or `'critter'`) used when no custom image is shown. */
  variant?: AvatarStyle | null;
  /** User UUID owning a custom uploaded avatar (defaults to `seed` when `avatarUpdatedAt` is set). */
  userId?: string | null;
  /** Timestamp of the user's custom uploaded avatar image; omit or pass `null` to force the generated SVG. */
  avatarUpdatedAt?: string | null;
  /** Optional local preview URL (e.g. an unsaved `URL.createObjectURL` file selection). */
  previewUrl?: string | null;
  /** Frame geometry (`'squircle'` default, `'circle'` for header/profile hero avatars). */
  shape?: 'squircle' | 'circle';
  /** Square pixel size (`18` table cell, `22` header, `24` rows/comments, `28` portal comments, `36`–`80` previews). */
  size?: number;
  /** Accessible name when shown standalone; omit when the avatar sits beside a visible name. */
  label?: string;
  /** Extra class names for layout placement. */
  className?: string;
}

/**
 * User avatar displaying a custom uploaded image (when `avatarUpdatedAt` or `previewUrl` is present)
 * or falling back cleanly to a deterministic flat inline SVG (`emblem` or `critter`) colored by
 * `--avatar-{n}-*` theme tokens.
 */
export function UserAvatar({
  seed,
  variant,
  userId,
  avatarUpdatedAt,
  previewUrl,
  shape = 'squircle',
  size = 24,
  label,
  className,
}: UserAvatarProps) {
  const style = normalizeAvatarStyle(variant);
  const palette = resolveAvatarPaletteIndex(seed);
  const resolvedUserId = userId ?? seed;
  const cachedImageUrl = useAvatarImageUrl(
    previewUrl ? null : resolvedUserId,
    previewUrl ? null : avatarUpdatedAt,
  );
  const imageSrc = previewUrl || cachedImageUrl;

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

  if (imageSrc) {
    return (
      <img
        src={imageSrc}
        alt={label ?? ''}
        aria-hidden={label ? undefined : true}
        width={size}
        height={size}
        style={{ width: size, height: size }}
        className={cn(
          'kinet-avatar kinet-avatar-frame shrink-0 border border-border bg-muted object-cover',
          shape === 'circle' ? 'rounded-full' : 'rounded-[22%]',
          className,
        )}
        data-avatar-variant="custom"
        data-avatar-palette={palette}
      />
    );
  }

  const a11y = label
    ? { role: 'img' as const, 'aria-label': label }
    : { 'aria-hidden': true as const, focusable: 'false' as const };

  const outerRadius = shape === 'circle' ? '32' : '14';
  const frameRadius = shape === 'circle' ? '31.25' : '13.5';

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
      <rect width="64" height="64" rx={outerRadius} fill={token('bg')} />
      {motif}
      <rect
        className="kinet-avatar-frame"
        x="0.75"
        y="0.75"
        width="62.5"
        height="62.5"
        rx={frameRadius}
        fill="none"
        stroke={token('border')}
        strokeWidth="1.5"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}
