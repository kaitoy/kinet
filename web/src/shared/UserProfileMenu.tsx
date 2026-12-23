import { ChevronRight, LogOut, Moon, Sun } from 'lucide-react';
import { useState } from 'react';
import { useAuth } from '@/auth/AuthContext';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { RoleBadge } from './DesignPrimitives';
import { UserAvatar } from './UserAvatar';
import { normalizeAvatarStyle } from './avatarGenerator';
import { useThemePreference } from './theme';

/** Props for {@link UserProfileMenu}. */
export interface UserProfileMenuProps {
  /** Opens the signed-in user's Profile view. */
  onOpenProfile: () => void;
  /** Signs the user out (workbench callers clear PowerSync before revoking the session). */
  onSignOut: () => Promise<void> | void;
  /** Compact sizing for the Operator Workbench top bar. */
  compact?: boolean;
  /** Optional extra class names applied to the trigger button. */
  className?: string;
}

/**
 * Signed-in app-bar avatar button opening the account menu:
 * - User name, email, and role badge item opening the Profile page (avatar style & custom image upload)
 * - Centered visual pill toggle switching between Light (`LIGHT` + Sun) and Dark (`DARK` + Moon)
 * - Sign Out action
 */
export function UserProfileMenu({
  onOpenProfile,
  onSignOut,
  compact = false,
  className,
}: UserProfileMenuProps) {
  const { user } = useAuth();
  const { resolvedTheme, setDisplayMode } = useThemePreference();
  const [open, setOpen] = useState(false);
  const [signingOut, setSigningOut] = useState(false);

  if (!user) {
    return null;
  }

  const currentStyle = normalizeAvatarStyle(user.avatar_style);
  const triggerAvatarSize = compact ? 32 : 36;
  const isDark = resolvedTheme === 'dark';

  async function handleSignOut() {
    if (signingOut) {
      return;
    }
    setSigningOut(true);
    setOpen(false);
    try {
      await onSignOut();
    } finally {
      setSigningOut(false);
    }
  }

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <Tooltip>
        <TooltipTrigger asChild>
          <DropdownMenuTrigger asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={`${user.display_name} — Account menu`}
              data-testid="user-menu-button"
              className={cn(
                'relative shrink-0 rounded-full p-0 ring-1 ring-border transition-colors hover:ring-primary/60 [@media(pointer:coarse)]:size-11',
                compact ? 'size-8' : 'size-9',
                className,
              )}
            >
              <UserAvatar
                seed={user.id}
                userId={user.id}
                variant={currentStyle}
                avatarUpdatedAt={user.avatar_updated_at}
                shape="circle"
                size={triggerAvatarSize}
                className={compact ? 'size-8' : 'size-9'}
              />
            </Button>
          </DropdownMenuTrigger>
        </TooltipTrigger>
        <TooltipContent side="bottom">{user.display_name}</TooltipContent>
      </Tooltip>

      <DropdownMenuContent align="end" className="min-w-60">
        <DropdownMenuItem
          onSelect={() => {
            setOpen(false);
            onOpenProfile();
          }}
          className="items-center gap-2.5 py-2"
        >
          <UserAvatar
            seed={user.id}
            userId={user.id}
            variant={currentStyle}
            avatarUpdatedAt={user.avatar_updated_at}
            shape="circle"
            size={32}
            className="size-8"
          />
          <div className="flex min-w-0 flex-1 flex-col items-start">
            <span className="w-full truncate text-sm font-semibold text-foreground">
              {user.display_name}
            </span>
            <span className="w-full truncate font-mono text-xs text-muted-foreground">
              {user.email}
            </span>
            <div className="mt-1.5">
              <RoleBadge role={user.role} />
            </div>
          </div>
          <ChevronRight
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
            focusable="false"
          />
        </DropdownMenuItem>

        <DropdownMenuSeparator />

        <DropdownMenuItem
          aria-label={isDark ? 'Dark mode — switch to light mode' : 'Light mode — switch to dark mode'}
          data-display-mode={isDark ? 'dark' : 'light'}
          onSelect={(event) => {
            // Keep menu open on display-only toggle so the sliding pill transition is immediately visible.
            event.preventDefault();
            setDisplayMode(isDark ? 'light' : 'dark');
          }}
          className="group justify-center py-2 focus:bg-transparent focus:text-foreground"
        >
          <span
            className={cn(
              'relative inline-flex h-8 w-24 shrink-0 items-center rounded-full border p-[3px] select-none motion-safe:transition-colors duration-[var(--motion-duration-base)] group-focus-visible:ring-2 group-focus-visible:ring-ring group-focus-visible:ring-offset-2 group-focus-visible:ring-offset-popover forced-colors:border-[ButtonText]',
              isDark
                ? 'border-[oklch(0.36_0.025_265)] bg-[oklch(0.24_0.022_268)] text-[oklch(0.86_0.018_260)]'
                : 'border-[oklch(0.70_0.145_84)] bg-[oklch(0.81_0.160_86)] text-[oklch(0.28_0.060_72)]',
            )}
          >
            <span
              className={cn(
                'w-full text-center font-sans text-[0.6875rem] leading-none font-bold tracking-[0.06em] uppercase',
                isDark ? 'ps-7 pe-2' : 'ps-2 pe-7',
              )}
            >
              {isDark ? 'DARK' : 'LIGHT'}
            </span>
            <span
              aria-hidden="true"
              className={cn(
                'absolute start-[3px] top-1/2 flex size-6 -translate-y-1/2 items-center justify-center rounded-full bg-white shadow-xs motion-safe:transition-transform duration-[var(--motion-duration-base)] forced-colors:border forced-colors:border-[ButtonText]',
                isDark ? 'translate-x-0' : 'translate-x-16',
              )}
            >
              {isDark ? (
                <Moon
                  className="size-3.5 fill-current text-[oklch(0.24_0.022_268)]"
                  aria-hidden="true"
                  focusable="false"
                />
              ) : (
                <Sun
                  className="size-3.5 text-[oklch(0.62_0.155_78)]"
                  strokeWidth={2.4}
                  aria-hidden="true"
                  focusable="false"
                />
              )}
            </span>
          </span>
        </DropdownMenuItem>

        <DropdownMenuSeparator />

        <DropdownMenuItem
          disabled={signingOut}
          onSelect={() => {
            void handleSignOut();
          }}
        >
          <LogOut className="size-4 shrink-0" aria-hidden="true" focusable="false" />
          <span>Sign Out</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
