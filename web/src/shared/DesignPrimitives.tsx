import { useEffect, useId, useState } from 'react';
import { useThemePreference, type ThemePreference } from './theme';
import {
  DEFAULT_TICKET_SCHEMA,
  PRIORITY_TIER_GLYPHS,
  STATUS_SLOT_GLYPHS,
  formatPriorityLabel,
  formatStatusLabel,
  resolvePrioritySemanticTier,
  resolveStatusSemanticSlot,
} from './ticketSchema';
import {
  TICKET_TYPE_LABELS,
  USER_ROLE_LABELS,
  type TicketSchemaBundle,
  type TicketType,
  type UserRole,
} from './types';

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
  return (
    <svg
      className="badge-glyph-svg"
      viewBox="0 0 12 12"
      width="11"
      height="11"
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="2.25" y="1.75" width="2.5" height="8.5" rx="0.75" />
      <rect x="7.25" y="1.75" width="2.5" height="8.5" rx="0.75" />
    </svg>
  );
}

/** Monochrome `currentColor` padlock icon for internal operator notes (never color emoji). */
export function InternalLockIcon() {
  return (
    <svg
      className="badge-glyph-svg"
      viewBox="0 0 14 14"
      width="12"
      height="12"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="2.75" y="6.25" width="8.5" height="6" rx="1.5" />
      <path d="M4.75 6.25V4.5a2.25 2.25 0 0 1 4.5 0v1.75" />
    </svg>
  );
}

/** Props for {@link ThemeToggle}. */
export interface ThemeToggleProps {
  /** Optional extra class name for layout placement (e.g. compact header bar). */
  className?: string;
}

/**
 * Compact Light / Dark / System theme selector synchronized with `kinet.theme`,
 * `<html>[data-theme]`, and `<meta name="color-scheme">`.
 */
export function ThemeToggle({ className }: ThemeToggleProps) {
  const { preference, systemTheme, setPreference } = useThemePreference();

  return (
    <select
      aria-label="Color theme"
      className={className ? `theme-toggle ${className}` : 'theme-toggle'}
      value={preference}
      onChange={(event) => setPreference(event.target.value as ThemePreference)}
    >
      <option value="system">System ({systemTheme === 'dark' ? 'Dark' : 'Light'})</option>
      <option value="light">Light</option>
      <option value="dark">Dark</option>
    </select>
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
 * Lifecycle status pill combining a contrast-verified semantic slot triplet with
 * an `aria-hidden` leading geometric glyph.
 */
export function StatusPill({
  schema = DEFAULT_TICKET_SCHEMA,
  ticketType,
  status,
  label: labelProp,
}: StatusPillProps) {
  const slot = resolveStatusSemanticSlot(schema, ticketType, status);
  const label = labelProp ?? formatStatusLabel(schema, ticketType, status);

  return (
    <span
      className={`ops-status-pill ops-status-slot-${slot}`}
      data-status-slot={slot}
      title={label}
    >
      {slot === 'waiting' ? (
        <WaitingPauseIcon />
      ) : (
        <span className="badge-glyph" aria-hidden="true">
          {STATUS_SLOT_GLYPHS[slot]}
        </span>
      )}
      <span className="badge-label">{label}</span>
    </span>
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
 * Priority / severity badge resolving to semantic tiers (`critical`, `high`, `medium`,
 * `low`, or neutral `custom`) paired with an `aria-hidden` directional glyph.
 */
export function PriorityBadge({
  schema = DEFAULT_TICKET_SCHEMA,
  priority,
  label: labelProp,
}: PriorityBadgeProps) {
  const tier = resolvePrioritySemanticTier(priority);
  const label = labelProp ?? formatPriorityLabel(schema, priority);

  return (
    <span
      className={`ops-badge ops-badge-priority ops-prio-tier-${tier} ops-prio-${priority}`}
      data-priority-tier={tier}
      title={label}
    >
      <span className="badge-glyph" aria-hidden="true">
        {PRIORITY_TIER_GLYPHS[tier]}
      </span>
      <span className="badge-label">{label}</span>
    </span>
  );
}

/** Props for {@link TicketTypeBadge}. */
export interface TicketTypeBadgeProps {
  /** ITSM ticket type key. */
  ticketType: TicketType;
}

/** Semantic chip for one of the six fixed ITSM ticket types. */
export function TicketTypeBadge({ ticketType }: TicketTypeBadgeProps) {
  const label = TICKET_TYPE_LABELS[ticketType];
  return (
    <span className={`ops-badge ops-badge-type ops-type-${ticketType}`} title={label}>
      <span className="badge-label">{label}</span>
    </span>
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
  const baseClass = variant === 'header' ? 'role-badge' : 'ops-badge';
  return <span className={`${baseClass} ops-role-badge-${role}`}>{label}</span>;
}

/** Props for {@link UserStatusBadge}. */
export interface UserStatusBadgeProps {
  /** Whether the user account is active. */
  isActive: boolean;
}

/** Account status pill pairing `✓ Active` (emerald) or `⊘ Inactive` (neutral). */
export function UserStatusBadge({ isActive }: UserStatusBadgeProps) {
  return (
    <span
      className={`ops-badge ${isActive ? 'ops-status-badge-active' : 'ops-status-badge-inactive'}`}
    >
      <span className="badge-glyph" aria-hidden="true">
        {isActive ? '✓' : '⊘'}
      </span>
      <span className="badge-label">{isActive ? 'Active' : 'Inactive'}</span>
    </span>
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
