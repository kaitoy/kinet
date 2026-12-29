import {
  ArrowDown,
  ArrowLeft,
  ArrowUp,
  Ban,
  Bug,
  Building2,
  Check,
  Circle,
  CircleDot,
  CircleHelp,
  Dot,
  Flame,
  GitBranch,
  Globe,
  Inbox,
  Lock,
  MailCheck,
  MailWarning,
  Minus,
  Monitor,
  Moon,
  OctagonAlert,
  Pause,
  Rocket,
  ShieldCheck,
  Sun,
  User,
  UserCog,
  type LucideIcon,
} from 'lucide-react';
import { useEffect, useId, useState, type ComponentProps, type ReactNode } from 'react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';
import { useThemePreference, type ThemePreference } from './theme';
import {
  DEFAULT_TICKET_SCHEMA,
  formatPriorityLabel,
  formatStatusLabel,
  resolvePrioritySemanticTier,
  resolveStatusSemanticSlot,
  type PrioritySemanticTier,
  type StatusSemanticSlot,
} from './ticketSchema';
import {
  TICKET_TYPE_LABELS,
  USER_ROLE_LABELS,
  type CommentVisibility,
  type TicketSchemaBundle,
  type TicketType,
  type UserRole,
} from './types';

const DOMAIN_BADGE_BASE_CLASS =
  'max-w-64 overflow-hidden font-mono text-[0.71875rem] leading-[1.3913] tabular-nums forced-colors:border-[CanvasText]';

const STATUS_SLOT_CLASSES: Record<StatusSemanticSlot, string> = {
  closed:
    'border-[var(--color-border)] bg-[var(--color-surface-subtle)] text-[var(--color-ink-muted)]',
  initial:
    'border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)]',
  waiting:
    'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
  resolved:
    'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
  active:
    'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
};

const STATUS_SLOT_ICONS: Record<Exclude<StatusSemanticSlot, 'waiting'>, LucideIcon> = {
  closed: Ban,
  initial: Circle,
  resolved: Check,
  active: CircleDot,
};

const PRIORITY_TIER_META: Record<PrioritySemanticTier, { classes: string; Icon: LucideIcon }> = {
  critical: {
    classes:
      'border-[1.5px] border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
    Icon: OctagonAlert,
  },
  high: {
    classes:
      'border-[var(--color-high-border)] bg-[var(--color-high-bg)] text-[var(--color-high-fg)]',
    Icon: ArrowUp,
  },
  medium: {
    classes:
      'border-[var(--color-border)] bg-[var(--color-surface-subtle)] text-[var(--color-ink-secondary)]',
    Icon: Minus,
  },
  low: {
    classes:
      'border-[var(--color-border)] bg-[var(--color-surface)] text-[var(--color-ink-muted)]',
    Icon: ArrowDown,
  },
  custom: {
    classes:
      'border-[var(--color-border)] bg-[var(--color-surface-subtle)] text-[var(--color-ink-secondary)]',
    Icon: Dot,
  },
};

const TICKET_TYPE_META: Record<TicketType, { classes: string; Icon: LucideIcon }> = {
  incident: {
    classes:
      'border-[var(--color-critical-border)] bg-[var(--color-critical-bg)] text-[var(--color-critical-fg)]',
    Icon: Flame,
  },
  change_request: {
    classes:
      'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
    Icon: GitBranch,
  },
  inquiry: {
    classes:
      'border-[var(--color-info-border)] bg-[var(--color-info-bg)] text-[var(--color-info-fg)]',
    Icon: CircleHelp,
  },
  problem: {
    classes:
      'border-[var(--color-problem-border)] bg-[var(--color-problem-bg)] text-[var(--color-problem-fg)]',
    Icon: Bug,
  },
  release: {
    classes:
      'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
    Icon: Rocket,
  },
  request: {
    classes:
      'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]',
    Icon: Inbox,
  },
};

const USER_ROLE_META: Record<UserRole, { classes: string; Icon: LucideIcon }> = {
  super_admin: {
    classes:
      'border-[var(--color-problem-border)] bg-[var(--color-problem-bg)] text-[var(--color-problem-fg)]',
    Icon: Building2,
  },
  admin: {
    classes:
      'border-[var(--color-problem-border)] bg-[var(--color-problem-bg)] text-[var(--color-problem-fg)]',
    Icon: ShieldCheck,
  },
  operator: {
    classes:
      'border-[var(--color-accent-border)] bg-[var(--color-accent-soft)] text-[var(--color-on-accent-soft)]',
    Icon: UserCog,
  },
  requester: {
    classes:
      'border-[var(--color-border)] bg-[var(--color-surface-subtle)] text-[var(--color-ink-muted)]',
    Icon: User,
  },
};

function renderBadgeLucideIcon(Icon: LucideIcon) {
  return <Icon className="size-3 shrink-0 text-current" aria-hidden="true" focusable="false" />;
}

interface DomainBadgeShellProps {
  icon: ReactNode;
  label: string;
  className: string;
  title?: string;
  'data-status-slot'?: StatusSemanticSlot;
  'data-priority-tier'?: PrioritySemanticTier;
  'data-ticket-type'?: TicketType;
  'data-role'?: UserRole;
  'data-user-status'?: 'active' | 'inactive';
  'data-email-verification'?: 'verified' | 'unverified';
}

function DomainBadgeShell({ icon, label, className, ...rest }: DomainBadgeShellProps) {
  return (
    <Badge variant="outline" className={cn(DOMAIN_BADGE_BASE_CLASS, className)} {...rest}>
      {icon}
      <span className="badge-label truncate">{label}</span>
    </Badge>
  );
}

/** Props for {@link KineticLogoMark}. */
export interface KineticLogoMarkProps {
  /** Square icon size in CSS pixels (`28` on Login card, `22` in app headers). */
  size?: 22 | 28;
}

/**
 * Inline geometric "Kinetic K" emblem mark that responds immediately to `data-theme`
 * via CSS custom properties without relying on OS `prefers-color-scheme` image swaps.
 */
export function KineticLogoMark({ size = 22 }: KineticLogoMarkProps) {
  const uid = useId().replace(/:/g, '');
  const bgGradientId = `kinet-emblem-bg-${uid}`;
  const pulseGradientId = `kinet-emblem-pulse-${uid}`;

  return (
    <svg
      className="kinet-logo-mark"
      viewBox="0 0 68 68"
      width={size}
      height={size}
      aria-hidden="true"
      focusable="false"
    >
      <defs>
        <linearGradient id={bgGradientId} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="var(--logo-emblem-start)" />
          <stop offset="100%" stopColor="var(--logo-emblem-end)" />
        </linearGradient>
        <linearGradient id={pulseGradientId} x1="0%" y1="0%" x2="100%" y2="0%">
          <stop offset="0%" stopColor="var(--logo-pulse-start)" />
          <stop offset="100%" stopColor="var(--logo-pulse-end)" />
        </linearGradient>
      </defs>
      <rect x="4" y="4" width="60" height="60" rx="14" fill={`url(#${bgGradientId})`} />
      <rect
        x="5"
        y="5"
        width="58"
        height="58"
        rx="13"
        fill="none"
        stroke="#ffffff"
        strokeOpacity="0.2"
        strokeWidth="1"
      />
      <rect x="18" y="17" width="8" height="34" rx="3" fill="#ffffff" />
      <path d="M 46 17 L 31 34 L 47 51 L 37.5 51 L 26 37.5 L 26 30.5 L 37 17 Z" fill="#ffffff" />
      <path
        d="M 45 27 L 53 34 L 45 41 L 41.5 37.8 L 46 34 L 41.5 30.2 Z"
        fill={`url(#${pulseGradientId})`}
      />
    </svg>
  );
}

/** Monochrome `currentColor` pause-bars icon for waiting/hold lifecycle status pills. */
export function WaitingPauseIcon() {
  return <Pause className="size-3 shrink-0" aria-hidden="true" focusable="false" />;
}

/** Monochrome `currentColor` padlock icon for internal operator notes (never color emoji). */
export function InternalLockIcon() {
  return <Lock className="size-3 shrink-0" aria-hidden="true" focusable="false" />;
}

/** Icon + label content for a `public` / `internal` visibility (badges and select items). */
export function VisibilityLabel({ visibility }: { visibility: CommentVisibility }) {
  return visibility === 'internal' ? (
    <>
      <InternalLockIcon />
      <span>Internal</span>
    </>
  ) : (
    <>
      <Globe className="size-3 shrink-0" aria-hidden="true" focusable="false" />
      <span>Public</span>
    </>
  );
}

/** Props for {@link VisibilityBadge}; extra props (e.g. `data-*`) pass through to the badge. */
export interface VisibilityBadgeProps extends ComponentProps<typeof Badge> {
  /** Comment or attachment visibility. */
  visibility: CommentVisibility;
}

/** Amber `Internal` (padlock) or green `Public` (globe) visibility badge. */
export function VisibilityBadge({ visibility, className, ...props }: VisibilityBadgeProps) {
  return (
    <Badge
      variant="outline"
      className={cn(
        'font-mono text-[0.71875rem]',
        visibility === 'internal'
          ? 'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]'
          : 'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]',
        className,
      )}
      {...props}
    >
      <VisibilityLabel visibility={visibility} />
    </Badge>
  );
}

/** Props for {@link ThemeToggle}. */
export interface ThemeToggleProps {
  /** Optional extra class name for layout placement (e.g. compact header bar). */
  className?: string;
}

const THEME_TRIGGER_META: Record<ThemePreference, { label: string; Icon: LucideIcon }> = {
  system: { label: 'System', Icon: Monitor },
  light: { label: 'Light', Icon: Sun },
  dark: { label: 'Dark', Icon: Moon },
};

/**
 * Compact Light / Dark / System theme selector implemented with shadcn `DropdownMenu`
 * and synchronized with `kinet.theme`, `<html>[data-theme]`, and `<meta name="color-scheme">`.
 */
export function ThemeToggle({ className }: ThemeToggleProps) {
  const { preference, systemTheme, setPreference } = useThemePreference();
  const activeMeta = THEME_TRIGGER_META[preference];
  const TriggerIcon = activeMeta.Icon;

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          variant="outline"
          size="sm"
          aria-label="Color theme"
          className={cn('gap-1.5 font-semibold', className)}
        >
          <TriggerIcon className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
          <span>{activeMeta.label}</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuRadioGroup
          value={preference}
          onValueChange={(value) => setPreference(value as ThemePreference)}
        >
          <DropdownMenuRadioItem value="system">
            <Monitor className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>System ({systemTheme === 'dark' ? 'Dark' : 'Light'})</span>
          </DropdownMenuRadioItem>
          <DropdownMenuRadioItem value="light">
            <Sun className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>Light</span>
          </DropdownMenuRadioItem>
          <DropdownMenuRadioItem value="dark">
            <Moon className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>Dark</span>
          </DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Props for {@link StatusPill}. */
export interface StatusPillProps {
  /** Active ticket schema bundle (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  /** Ticket type used to look up per-type status options. */
  ticketType: TicketType;
  /** Status option key. */
  status: string;
  /** Optional explicit label override (defaults to schema-formatted status label). */
  label?: string;
}

/**
 * Lifecycle status pill built on shadcn `Badge`, pairing a contrast-verified semantic
 * slot triplet with a monochrome `aria-hidden="true"` Lucide icon.
 */
export function StatusPill({
  schema = DEFAULT_TICKET_SCHEMA,
  ticketType,
  status,
  label: labelProp,
}: StatusPillProps) {
  const slot = resolveStatusSemanticSlot(schema, ticketType, status);
  const label = labelProp ?? formatStatusLabel(schema, ticketType, status);
  const icon = slot === 'waiting' ? <WaitingPauseIcon /> : renderBadgeLucideIcon(STATUS_SLOT_ICONS[slot]);

  return (
    <DomainBadgeShell
      icon={icon}
      label={label}
      className={STATUS_SLOT_CLASSES[slot]}
      data-status-slot={slot}
      title={label}
    />
  );
}

/** Props for {@link PriorityBadge}. */
export interface PriorityBadgeProps {
  /** Active ticket schema bundle (defaults to {@link DEFAULT_TICKET_SCHEMA}). */
  schema?: TicketSchemaBundle;
  /** Priority or severity option key. */
  priority: string;
  /** Optional explicit label override (defaults to schema-formatted priority label). */
  label?: string;
}

/**
 * Priority / severity badge built on shadcn `Badge`, resolving to semantic tiers
 * (`critical`, `high`, `medium`, `low`, or neutral `custom` fallback) paired with a
 * monochrome `aria-hidden="true"` Lucide icon.
 */
export function PriorityBadge({
  schema = DEFAULT_TICKET_SCHEMA,
  priority,
  label: labelProp,
}: PriorityBadgeProps) {
  const tier = resolvePrioritySemanticTier(priority);
  const label = labelProp ?? formatPriorityLabel(schema, priority);
  const meta = PRIORITY_TIER_META[tier];

  return (
    <DomainBadgeShell
      icon={renderBadgeLucideIcon(meta.Icon)}
      label={label}
      className={meta.classes}
      data-priority-tier={tier}
      title={label}
    />
  );
}

/** Props for {@link TicketTypeBadge}. */
export interface TicketTypeBadgeProps {
  /** ITSM ticket type key. */
  ticketType: TicketType;
}

/** Semantic chip for one of the six fixed ITSM ticket types with a distinct monochrome icon. */
export function TicketTypeBadge({ ticketType }: TicketTypeBadgeProps) {
  const label = TICKET_TYPE_LABELS[ticketType];
  const meta = TICKET_TYPE_META[ticketType];

  return (
    <DomainBadgeShell
      icon={renderBadgeLucideIcon(meta.Icon)}
      label={label}
      className={meta.classes}
      data-ticket-type={ticketType}
      title={label}
    />
  );
}

/** Props for {@link RoleBadge}. */
export interface RoleBadgeProps {
  /** User authorization role. */
  role: UserRole;
  /** Render lowercase monospace header style (`admin`) vs title-case table badge (`Admin`). */
  variant?: 'header' | 'table';
}

/** Semantic role badge (`admin` plum, `operator` cobalt, `requester` neutral). */
export function RoleBadge({ role, variant = 'table' }: RoleBadgeProps) {
  const label = variant === 'header' ? role : USER_ROLE_LABELS[role];
  const meta = USER_ROLE_META[role];

  return (
    <DomainBadgeShell
      icon={renderBadgeLucideIcon(meta.Icon)}
      label={label}
      className={cn(meta.classes, variant === 'header' && 'gap-1.5')}
      data-role={role}
      title={USER_ROLE_LABELS[role]}
    />
  );
}

/** Props for {@link UserStatusBadge}. */
export interface UserStatusBadgeProps {
  /** Whether the user account is active. */
  isActive: boolean;
}

/** Account status pill pairing emerald `Check` + `Active` or neutral `Ban` + `Inactive`. */
export function UserStatusBadge({ isActive }: UserStatusBadgeProps) {
  const label = isActive ? 'Active' : 'Inactive';
  const classes = isActive
    ? 'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]'
    : 'border-[var(--color-border)] bg-[var(--color-surface-subtle)] text-[var(--color-ink-muted)]';

  return (
    <DomainBadgeShell
      icon={renderBadgeLucideIcon(isActive ? Check : Ban)}
      label={label}
      className={classes}
      data-user-status={isActive ? 'active' : 'inactive'}
      title={label}
    />
  );
}

/** Props for {@link EmailVerificationBadge}. */
export interface EmailVerificationBadgeProps {
  /** Whether the user's current email address has been verified. */
  verified: boolean;
}

/** Email verification status pill pairing emerald `MailCheck` + `Verified` or amber `MailWarning` + `Unverified`. */
export function EmailVerificationBadge({ verified }: EmailVerificationBadgeProps) {
  const label = verified ? 'Verified' : 'Unverified';
  const classes = verified
    ? 'border-[var(--color-resolved-border)] bg-[var(--color-resolved-bg)] text-[var(--color-resolved-fg)]'
    : 'border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)]';

  return (
    <DomainBadgeShell
      icon={renderBadgeLucideIcon(verified ? MailCheck : MailWarning)}
      label={label}
      className={classes}
      data-email-verification={verified ? 'verified' : 'unverified'}
      title={label}
    />
  );
}

/** Props for {@link WorkspaceViewHeader}. */
export interface WorkspaceViewHeaderProps {
  /** View heading text. */
  title: ReactNode;
  /** Optional count label shown beside the title (e.g. `3 groups`). */
  count?: ReactNode;
  /** Called by the back button; the button is hidden when omitted. */
  onBack?: () => void;
  /** Back button label. */
  backLabel?: string;
  /** Extra action buttons rendered after the back button. */
  actions?: ReactNode;
}

/** Title row shared by Operator Workbench admin views: heading, optional count, back button, and actions. */
export function WorkspaceViewHeader({
  title,
  count,
  onBack,
  backLabel = 'Back to Tickets',
  actions,
}: WorkspaceViewHeaderProps) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <div className="inline-flex flex-wrap items-baseline gap-2.5">
        <h2 className="text-xl leading-[1.3] font-bold tracking-[-0.01em] text-foreground">{title}</h2>
        {count !== undefined && (
          <span className="font-mono text-xs font-medium text-muted-foreground tabular-nums">{count}</span>
        )}
      </div>
      <div className="inline-flex flex-wrap items-center gap-2">
        {onBack && (
          <Button type="button" variant="outline" size="compact" onClick={onBack}>
            <ArrowLeft className="size-3.5 shrink-0" aria-hidden="true" focusable="false" />
            <span>{backLabel}</span>
          </Button>
        )}
        {actions}
      </div>
    </div>
  );
}

/**
 * Delays displaying a pending/loading indicator by `delayMs` (default `200ms`, matching
 * `--motion-pending-delay`) so fast REST responses swap directly to content without flicker.
 */
export function useDelayedPending(pending: boolean, delayMs = 200): boolean {
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    if (!pending) {
      setVisible(false);
      return;
    }
    const timer = window.setTimeout(() => {
      setVisible(true);
    }, delayMs);
    return () => {
      window.clearTimeout(timer);
    };
  }, [pending, delayMs]);

  return pending && visible;
}
