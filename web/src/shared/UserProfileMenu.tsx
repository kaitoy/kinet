import { ChevronDown } from 'lucide-react';
import { useState } from 'react';
import { useAuth } from '@/auth/AuthContext';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';
import { UserAvatar } from './UserAvatar';
import { getErrorMessage } from './api';
import { normalizeAvatarStyle } from './avatarGenerator';
import { AVATAR_STYLES, AVATAR_STYLE_LABELS, type AvatarStyle } from './types';

/** Props for {@link UserProfileMenu}. */
export interface UserProfileMenuProps {
  /** Compact sizing for the Operator Workbench top bar. */
  compact?: boolean;
  /** Optional extra class names applied to the trigger button. */
  className?: string;
}

/**
 * Signed-in header user trigger combining the user's deterministic {@link UserAvatar},
 * display name and email, and a dropdown to switch their persisted avatar style between
 * `Kinet Emblem` and `Kinetic Critter` via `PATCH /api/v1/auth/me`.
 */
export function UserProfileMenu({ compact = false, className }: UserProfileMenuProps) {
  const { user, updateAvatarStyle } = useAuth();
  const [open, setOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!user) {
    return null;
  }

  const currentStyle = normalizeAvatarStyle(user.avatar_style);
  const avatarSize = compact ? 20 : 22;

  async function handleSelectStyle(nextValue: string) {
    if (saving) {
      return;
    }
    const nextStyle = normalizeAvatarStyle(nextValue);
    if (nextStyle === currentStyle) {
      setError(null);
      setOpen(false);
      return;
    }
    setSaving(true);
    setError(null);
    try {
      await updateAvatarStyle(nextStyle);
      setOpen(false);
    } catch (err) {
      setError(getErrorMessage(err, 'Unable to update avatar style.'));
    } finally {
      setSaving(false);
    }
  }

  return (
    <DropdownMenu
      open={open}
      onOpenChange={(nextOpen) => {
        if (nextOpen) {
          setError(null);
        }
        setOpen(nextOpen);
      }}
    >
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className={cn(
            'gap-2 px-2 font-normal text-muted-foreground hover:text-foreground',
            compact ? 'text-xs' : 'text-sm',
            className,
          )}
        >
          <UserAvatar
            seed={user.id}
            variant={currentStyle}
            size={avatarSize}
            className={compact ? 'size-5' : 'size-[22px]'}
          />
          <span>
            {user.display_name} ({user.email})
          </span>
          <ChevronDown className="size-3.5 shrink-0 opacity-70" aria-hidden="true" focusable="false" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-52">
        <DropdownMenuLabel>Avatar style</DropdownMenuLabel>
        <DropdownMenuRadioGroup
          value={currentStyle}
          onValueChange={(value) => {
            void handleSelectStyle(value as AvatarStyle);
          }}
        >
          {AVATAR_STYLES.map((style) => (
            <DropdownMenuRadioItem
              key={style}
              value={style}
              disabled={saving}
              onSelect={(event) => {
                // Keep the menu open while saving so API errors remain visible inside role="alert".
                event.preventDefault();
              }}
            >
              <UserAvatar seed={user.id} variant={style} size={24} className="size-6" />
              <span>{AVATAR_STYLE_LABELS[style]}</span>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {error ? (
          <>
            <DropdownMenuSeparator />
            <p
              role="alert"
              className="px-2 py-1.5 text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {error}
            </p>
          </>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
