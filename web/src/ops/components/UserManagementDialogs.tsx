import { AlertCircle, AlertTriangle, X } from 'lucide-react';
import { type FormEvent, type ReactNode, type RefObject, useEffect, useId, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button, buttonVariants } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';
import { cn } from '@/lib/utils';
import {
  MAX_PASSWORD_BYTES,
  MIN_PASSWORD_CHARS,
  PasswordInputWithToggle,
  validateConfirmPassword,
  validateNewPassword,
} from '@/shared/PasswordFields';
import { UserAvatar } from '@/shared/UserAvatar';
import {
  ApiClientError,
  apiFetch,
  getSessionEpoch,
  resetUserTotp,
  updateCurrentUser,
} from '@/shared/api';
import { normalizeAvatarStyle } from '@/shared/avatarGenerator';
import {
  AVATAR_STYLES,
  AVATAR_STYLE_LABELS,
  USER_ROLES,
  USER_ROLE_LABELS,
  type AvatarStyle,
  type ManagedUserRecord,
  type UserRole,
} from '@/shared/types';

const MAX_DISPLAY_NAME_CHARS = 200;

const ROLE_PRIVILEGE_RANK: Record<UserRole, number> = {
  super_admin: 3,
  requester: 0,
  operator: 1,
  admin: 2,
};

function validateDisplayName(raw: string): string | null {
  const trimmed = raw.trim();
  const charCount = Array.from(trimmed).length;
  if (charCount === 0) {
    return 'Display name is required.';
  }
  if (charCount > MAX_DISPLAY_NAME_CHARS) {
    return `Display name must be at most ${MAX_DISPLAY_NAME_CHARS} characters.`;
  }
  return null;
}

function validateEmail(raw: string): string | null {
  const normalized = raw.trim().toLowerCase();
  if (!normalized || /\s/.test(normalized)) {
    return 'Enter a valid email address.';
  }
  const parts = normalized.split('@');
  if (parts.length !== 2 || !parts[0] || !parts[1]) {
    return 'Enter a valid email address.';
  }
  return null;
}

function formatMutationError(error: unknown, fallback: string): string {
  if (error instanceof ApiClientError) {
    if (error.status === 409) {
      if (error.conflicts?.some((conflict) => conflict.field === 'email')) {
        return error.message && error.message !== 'Conflict'
          ? error.message
          : 'A user with this email address already exists.';
      }
      return error.message || 'This update conflicts with current user state.';
    }
    if (error.message) {
      return error.message;
    }
  }
  if (error instanceof Error && error.message) {
    return error.message;
  }
  return fallback;
}

interface UserDialogFrameProps {
  open: boolean;
  busy?: boolean;
  title: string;
  description: ReactNode;
  initialFocusRef?: RefObject<HTMLElement | null>;
  onClose: () => void;
  children: ReactNode;
}

function UserDialogFrame({
  open,
  busy = false,
  title,
  description,
  initialFocusRef,
  onClose,
  children,
}: UserDialogFrameProps) {
  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !busy) {
          onClose();
        }
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="max-h-[90dvh] overflow-y-auto sm:max-w-[32rem]"
        onOpenAutoFocus={(event) => {
          if (initialFocusRef?.current) {
            event.preventDefault();
            initialFocusRef.current.focus();
          }
        }}
        onEscapeKeyDown={(event) => {
          if (busy) {
            event.preventDefault();
          }
        }}
        onPointerDownOutside={(event) => {
          if (busy) {
            event.preventDefault();
          }
        }}
        onInteractOutside={(event) => {
          if (busy) {
            event.preventDefault();
          }
        }}
      >
        <DialogHeader className="pe-8 text-start">
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          aria-label="Close"
          disabled={busy}
          onClick={onClose}
          className="absolute top-4 end-4 size-7 rounded-[var(--radius-xs)] text-muted-foreground hover:bg-muted hover:text-foreground"
        >
          <X className="size-4" aria-hidden="true" focusable="false" />
        </Button>
        {children}
      </DialogContent>
    </Dialog>
  );
}

function useDialogSubmissionGuard(activeKey: string | null) {
  const activeKeyRef = useRef<string | null>(activeKey);
  const isMountedRef = useRef(true);
  const requestSeqRef = useRef(0);

  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      isMountedRef.current = false;
      requestSeqRef.current += 1;
    };
  }, []);

  useEffect(() => {
    activeKeyRef.current = activeKey;
    return () => {
      requestSeqRef.current += 1;
    };
  }, [activeKey]);

  const begin = () => {
    const requestSeq = ++requestSeqRef.current;
    const targetKey = activeKeyRef.current;
    return () =>
      isMountedRef.current &&
      activeKeyRef.current !== null &&
      activeKeyRef.current === targetKey &&
      requestSeq === requestSeqRef.current;
  };

  return { begin };
}

/** Props for {@link CreateUserDialog}. */
export interface CreateUserDialogProps {
  /** Whether the Create User modal dialog is currently open. */
  open: boolean;
  /** Called to close the modal dialog. */
  onClose: () => void;
  /** Called with the newly created user record after `POST /api/v1/users` succeeds. */
  onCreated: (user: ManagedUserRecord) => void;
}

/**
 * Accessible modal dialog for creating a new local user account via `POST /api/v1/users`.
 */
export function CreateUserDialog({ open, onClose, onCreated }: CreateUserDialogProps) {
  const idPrefix = useId();
  const displayNameRef = useRef<HTMLInputElement | null>(null);
  const emailRef = useRef<HTMLInputElement | null>(null);
  const passwordRef = useRef<HTMLInputElement | null>(null);
  const wasOpenRef = useRef(false);

  const [displayName, setDisplayName] = useState('');
  const [email, setEmail] = useState('');
  const [role, setRole] = useState<UserRole>('operator');
  const [avatarStyle, setAvatarStyle] = useState<AvatarStyle>('emblem');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);

  const [displayNameError, setDisplayNameError] = useState<string | null>(null);
  const [emailError, setEmailError] = useState<string | null>(null);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const submissionGuard = useDialogSubmissionGuard(open ? 'create' : null);

  useEffect(() => {
    const justOpened = open && !wasOpenRef.current;
    wasOpenRef.current = open;
    if (!open) {
      setIsSubmitting(false);
      return;
    }
    if (justOpened) {
      setDisplayName('');
      setEmail('');
      setRole('operator');
      setAvatarStyle('emblem');
      setPassword('');
      setShowPassword(false);
      setDisplayNameError(null);
      setEmailError(null);
      setPasswordError(null);
      setSubmitError(null);
      setIsSubmitting(false);
    }
  }, [open]);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }

    const nextDisplayNameError = validateDisplayName(displayName);
    const nextEmailError = validateEmail(email);
    const nextPasswordError = validateNewPassword(password);

    setDisplayNameError(nextDisplayNameError);
    setEmailError(nextEmailError);
    setPasswordError(nextPasswordError);
    setSubmitError(null);

    if (nextDisplayNameError) {
      displayNameRef.current?.focus();
      return;
    }
    if (nextEmailError) {
      emailRef.current?.focus();
      return;
    }
    if (nextPasswordError) {
      passwordRef.current?.focus();
      return;
    }

    const isCurrentSubmission = submissionGuard.begin();
    setIsSubmitting(true);
    try {
      const created = await apiFetch<ManagedUserRecord>('/api/v1/users', {
        method: 'POST',
        body: JSON.stringify({
          display_name: displayName.trim(),
          email: email.trim().toLowerCase(),
          role,
          avatar_style: avatarStyle,
          password,
        }),
      });
      if (!isCurrentSubmission()) {
        return;
      }
      onCreated(created);
      onClose();
    } catch (error) {
      if (!isCurrentSubmission()) {
        return;
      }
      setSubmitError(formatMutationError(error, 'Unable to create user.'));
    } finally {
      if (isCurrentSubmission()) {
        setIsSubmitting(false);
      }
    }
  }

  return (
    <UserDialogFrame
      open={open}
      busy={isSubmitting}
      title="New User"
      description="Create a local user account with an assigned workspace role and initial password."
      initialFocusRef={displayNameRef}
      onClose={onClose}
    >
      <form onSubmit={(event) => void handleSubmit(event)} className="flex flex-col gap-4" noValidate>
        {submitError && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden="true" focusable="false" />
            <AlertDescription>{submitError}</AlertDescription>
          </Alert>
        )}

        <div className="flex flex-col gap-1.5">
          <Label
            htmlFor={`${idPrefix}-display-name`}
            className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
          >
            <span>Display Name</span>
            <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
              *
            </span>
          </Label>
          <Input
            ref={displayNameRef}
            id={`${idPrefix}-display-name`}
            name="display_name"
            type="text"
            required
            maxLength={MAX_DISPLAY_NAME_CHARS}
            autoComplete="off"
            aria-invalid={displayNameError ? 'true' : 'false'}
            aria-describedby={displayNameError ? `${idPrefix}-display-name-error` : undefined}
            value={displayName}
            onChange={(event) => {
              const nextValue = event.target.value;
              setDisplayName(nextValue);
              setSubmitError(null);
              if (displayNameError && !validateDisplayName(nextValue)) {
                setDisplayNameError(null);
              }
            }}
            onBlur={() => {
              if (displayName.length > 0 || displayNameError !== null) {
                setDisplayNameError(validateDisplayName(displayName));
              }
            }}
          />
          {displayNameError && (
            <p
              id={`${idPrefix}-display-name-error`}
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {displayNameError}
            </p>
          )}
        </div>

        <div className="flex flex-col gap-1.5">
          <Label
            htmlFor={`${idPrefix}-email`}
            className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
          >
            <span>Email</span>
            <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
              *
            </span>
          </Label>
          <Input
            ref={emailRef}
            id={`${idPrefix}-email`}
            name="email"
            type="email"
            inputMode="email"
            autoComplete="off"
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="none"
            required
            aria-invalid={emailError ? 'true' : 'false'}
            aria-describedby={emailError ? `${idPrefix}-email-error` : undefined}
            value={email}
            onChange={(event) => {
              const nextValue = event.target.value;
              setEmail(nextValue);
              setSubmitError(null);
              if (emailError && !validateEmail(nextValue)) {
                setEmailError(null);
              }
            }}
            onBlur={() => {
              if (email.length > 0 || emailError !== null) {
                setEmailError(validateEmail(email));
              }
            }}
          />
          {emailError && (
            <p
              id={`${idPrefix}-email-error`}
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {emailError}
            </p>
          )}
        </div>

        <div className="flex flex-col gap-1.5">
          <Label
            htmlFor={`${idPrefix}-role`}
            className="text-[0.78125rem] font-semibold text-muted-foreground"
          >
            Role
          </Label>
          <Select value={role} onValueChange={(nextValue) => setRole(nextValue as UserRole)}>
            <SelectTrigger id={`${idPrefix}-role`} className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {USER_ROLES.map((item) => (
                <SelectItem key={item} value={item}>
                  {USER_ROLE_LABELS[item]}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>

        <div className="flex flex-col gap-1.5">
          <Label
            htmlFor={`${idPrefix}-avatar-style`}
            className="text-[0.78125rem] font-semibold text-muted-foreground"
          >
            Avatar Style
          </Label>
          <div className="flex items-center gap-3">
            <UserAvatar
              seed={email.trim().toLowerCase() || displayName.trim() || 'new-user'}
              variant={avatarStyle}
              size={36}
            />
            <Select
              value={avatarStyle}
              onValueChange={(nextValue) => setAvatarStyle(normalizeAvatarStyle(nextValue))}
            >
              <SelectTrigger id={`${idPrefix}-avatar-style`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {AVATAR_STYLES.map((style) => (
                  <SelectItem key={style} value={style}>
                    {AVATAR_STYLE_LABELS[style]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>

        <PasswordInputWithToggle
          id={`${idPrefix}-password`}
          label="Initial Password"
          value={password}
          showPassword={showPassword}
          onToggleShowPassword={() => setShowPassword((prev) => !prev)}
          hint={`Minimum ${MIN_PASSWORD_CHARS} characters (maximum ${MAX_PASSWORD_BYTES} bytes).`}
          error={passwordError}
          inputRef={passwordRef}
          onChange={(nextValue) => {
            setPassword(nextValue);
            setSubmitError(null);
            if (passwordError && !validateNewPassword(nextValue)) {
              setPasswordError(null);
            }
          }}
          onBlur={() => {
            if (password.length > 0 || passwordError !== null) {
              setPasswordError(validateNewPassword(password));
            }
          }}
        />

        <DialogFooter className="pt-1">
          <Button type="button" variant="outline" disabled={isSubmitting} onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" className="min-w-28" disabled={isSubmitting}>
            {isSubmitting ? 'Creating...' : 'Create User'}
          </Button>
        </DialogFooter>
      </form>
    </UserDialogFrame>
  );
}

/** Props for {@link EditUserDialog}. */
export interface EditUserDialogProps {
  /** Whether the Edit User modal dialog is currently open. */
  open: boolean;
  /** Target user record to edit, or `null` when closed. */
  user: ManagedUserRecord | null;
  /** Signed-in admin user ID for self-demotion session revocation detection. */
  currentUserId: string;
  /** Whether the tenant security policy requires MFA for every member. */
  tenantRequireMfa?: boolean;
  /** Called to close the modal dialog. */
  onClose: () => void;
  /**
   * Called after `PATCH /api/v1/users/{id}` succeeds.
   * `sessionRevokedForSelf` is `true` when the signed-in admin downgraded their own role.
   */
  onUpdated: (user: ManagedUserRecord, sessionRevokedForSelf: boolean) => void;
}

/**
 * Accessible modal dialog for editing a user's display name, email, role, avatar style,
 * or two-factor authentication setting via `PATCH /api/v1/users/{id}`, surfacing
 * role-downgrade warnings and conflict errors inline.
 */
export function EditUserDialog({
  open,
  user,
  currentUserId,
  tenantRequireMfa = false,
  onClose,
  onUpdated,
}: EditUserDialogProps) {
  const idPrefix = useId();
  const displayNameRef = useRef<HTMLInputElement | null>(null);
  const emailRef = useRef<HTMLInputElement | null>(null);
  const prevOpenUserKeyRef = useRef<string | null>(null);

  const [displayName, setDisplayName] = useState('');
  const [email, setEmail] = useState('');
  const [role, setRole] = useState<UserRole>('operator');
  const [avatarStyle, setAvatarStyle] = useState<AvatarStyle>('emblem');
  const [totpEnabled, setTotpEnabled] = useState(false);

  const [displayNameError, setDisplayNameError] = useState<string | null>(null);
  const [emailError, setEmailError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const activeUserKey = open && user ? user.id : null;
  const submissionGuard = useDialogSubmissionGuard(activeUserKey);
  useEffect(() => {
    if (!activeUserKey) {
      setIsSubmitting(false);
    } else if (prevOpenUserKeyRef.current !== activeUserKey && user) {
      setDisplayName(user.display_name);
      setEmail(user.email);
      setRole(user.role);
      setAvatarStyle(normalizeAvatarStyle(user.avatar_style));
      setTotpEnabled(Boolean(user.totp_enabled));
      setDisplayNameError(null);
      setEmailError(null);
      setSubmitError(null);
      setIsSubmitting(false);
    }
    prevOpenUserKeyRef.current = activeUserKey;
  }, [activeUserKey, user]);

  const isRoleDowngrade = Boolean(user && ROLE_PRIVILEGE_RANK[role] < ROLE_PRIVILEGE_RANK[user.role]);
  const isSelf = Boolean(user && user.id === currentUserId);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!user || isSubmitting) {
      return;
    }

    const nextDisplayNameError = validateDisplayName(displayName);
    const nextEmailError = validateEmail(email);

    setDisplayNameError(nextDisplayNameError);
    setEmailError(nextEmailError);
    setSubmitError(null);

    if (nextDisplayNameError) {
      displayNameRef.current?.focus();
      return;
    }
    if (nextEmailError) {
      emailRef.current?.focus();
      return;
    }

    const trimmedName = displayName.trim();
    const normalizedEmail = email.trim().toLowerCase();
    const patchPayload: {
      display_name?: string;
      email?: string;
      role?: UserRole;
      avatar_style?: AvatarStyle;
      totp_enabled?: boolean;
    } = {};

    if (trimmedName !== user.display_name) {
      patchPayload.display_name = trimmedName;
    }
    if (normalizedEmail !== user.email.trim().toLowerCase()) {
      patchPayload.email = normalizedEmail;
    }
    if (role !== user.role) {
      patchPayload.role = role;
    }
    if (avatarStyle !== normalizeAvatarStyle(user.avatar_style)) {
      patchPayload.avatar_style = avatarStyle;
    }
    if (!tenantRequireMfa && totpEnabled !== user.totp_enabled) {
      patchPayload.totp_enabled = totpEnabled;
    }

    if (Object.keys(patchPayload).length === 0) {
      onClose();
      return;
    }

    const expectedEpoch = getSessionEpoch();
    const isCurrentSubmission = submissionGuard.begin();
    setIsSubmitting(true);
    try {
      const updated = await apiFetch<ManagedUserRecord>(
        `/api/v1/users/${encodeURIComponent(user.id)}`,
        {
          method: 'PATCH',
          body: JSON.stringify(patchPayload),
        },
      );
      if (!isCurrentSubmission()) {
        return;
      }
      const sessionRevokedForSelf =
        isSelf && ROLE_PRIVILEGE_RANK[updated.role] < ROLE_PRIVILEGE_RANK[user.role];
      if (isSelf && !sessionRevokedForSelf) {
        updateCurrentUser(
          {
            display_name: updated.display_name,
            email: updated.email,
            role: updated.role,
            avatar_style: normalizeAvatarStyle(updated.avatar_style),
            totp_enabled: updated.totp_enabled,
            totp_enrolled: updated.totp_enrolled,
          },
          expectedEpoch,
        );
      }
      onUpdated(updated, sessionRevokedForSelf);
      onClose();
    } catch (error) {
      if (!isCurrentSubmission()) {
        return;
      }
      setSubmitError(formatMutationError(error, 'Unable to update user.'));
    } finally {
      if (isCurrentSubmission()) {
        setIsSubmitting(false);
      }
    }
  }

  return (
    <UserDialogFrame
      open={open && user !== null}
      busy={isSubmitting}
      title="Edit User"
      description="Update the user's display name, email address, or role."
      initialFocusRef={displayNameRef}
      onClose={onClose}
    >
      {user && (
        <form onSubmit={(event) => void handleSubmit(event)} className="flex flex-col gap-4" noValidate>
          {submitError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{submitError}</AlertDescription>
            </Alert>
          )}

          <div className="flex flex-col gap-1.5">
            <Label
              htmlFor={`${idPrefix}-display-name`}
              className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
            >
              <span>Display Name</span>
              <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                *
              </span>
            </Label>
            <Input
              ref={displayNameRef}
              id={`${idPrefix}-display-name`}
              name="display_name"
              type="text"
              required
              maxLength={MAX_DISPLAY_NAME_CHARS}
              autoComplete="off"
              aria-invalid={displayNameError ? 'true' : 'false'}
              aria-describedby={displayNameError ? `${idPrefix}-display-name-error` : undefined}
              value={displayName}
              onChange={(event) => {
                const nextValue = event.target.value;
                setDisplayName(nextValue);
                setSubmitError(null);
                if (displayNameError && !validateDisplayName(nextValue)) {
                  setDisplayNameError(null);
                }
              }}
              onBlur={() => {
                if (displayName.length > 0 || displayNameError !== null) {
                  setDisplayNameError(validateDisplayName(displayName));
                }
              }}
            />
            {displayNameError && (
              <p
                id={`${idPrefix}-display-name-error`}
                className="text-xs font-medium text-[var(--color-critical-fg)]"
              >
                {displayNameError}
              </p>
            )}
          </div>

          <div className="flex flex-col gap-1.5">
            <Label
              htmlFor={`${idPrefix}-email`}
              className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
            >
              <span>Email</span>
              <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
                *
              </span>
            </Label>
            <Input
              ref={emailRef}
              id={`${idPrefix}-email`}
              name="email"
              type="email"
              inputMode="email"
              autoComplete="off"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              required
              aria-invalid={emailError ? 'true' : 'false'}
              aria-describedby={emailError ? `${idPrefix}-email-error` : undefined}
              value={email}
              onChange={(event) => {
                const nextValue = event.target.value;
                setEmail(nextValue);
                setSubmitError(null);
                if (emailError && !validateEmail(nextValue)) {
                  setEmailError(null);
                }
              }}
              onBlur={() => {
                if (email.length > 0 || emailError !== null) {
                  setEmailError(validateEmail(email));
                }
              }}
            />
            {emailError && (
              <p
                id={`${idPrefix}-email-error`}
                className="text-xs font-medium text-[var(--color-critical-fg)]"
              >
                {emailError}
              </p>
            )}
          </div>

          <div className="flex flex-col gap-1.5">
            <Label
              htmlFor={`${idPrefix}-role`}
              className="text-[0.78125rem] font-semibold text-muted-foreground"
            >
              Role
            </Label>
            <Select
              value={role}
              onValueChange={(nextValue) => {
                setRole(nextValue as UserRole);
                setSubmitError(null);
              }}
            >
              <SelectTrigger id={`${idPrefix}-role`} className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {USER_ROLES.map((item) => (
                  <SelectItem key={item} value={item}>
                    {USER_ROLE_LABELS[item]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>

          <div className="flex flex-col gap-1.5">
            <Label
              htmlFor={`${idPrefix}-avatar-style`}
              className="text-[0.78125rem] font-semibold text-muted-foreground"
            >
              Avatar Style
            </Label>
            <div className="flex items-center gap-3">
              <UserAvatar seed={user.id} variant={avatarStyle} size={36} />
              <Select
                value={avatarStyle}
                onValueChange={(nextValue) => {
                  setAvatarStyle(normalizeAvatarStyle(nextValue));
                  setSubmitError(null);
                }}
              >
                <SelectTrigger id={`${idPrefix}-avatar-style`} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {AVATAR_STYLES.map((style) => (
                    <SelectItem key={style} value={style}>
                      {AVATAR_STYLE_LABELS[style]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>

          <div className="flex flex-col gap-1.5 rounded-[var(--radius-control)] border border-border bg-muted/30 p-3">
            <div className="flex items-center justify-between gap-3">
              <Label
                htmlFor={`${idPrefix}-totp-enabled`}
                className="text-[0.8125rem] font-semibold text-foreground"
              >
                Two-factor authentication
              </Label>
              <Switch
                id={`${idPrefix}-totp-enabled`}
                checked={tenantRequireMfa ? true : totpEnabled}
                disabled={isSubmitting || tenantRequireMfa}
                aria-describedby={`${idPrefix}-totp-enabled-desc`}
                onCheckedChange={(checked) => {
                  setTotpEnabled(checked);
                  setSubmitError(null);
                }}
              />
            </div>
            <p
              id={`${idPrefix}-totp-enabled-desc`}
              className="text-xs leading-relaxed text-muted-foreground"
            >
              {tenantRequireMfa
                ? 'Required by tenant security policy. To recover a lost authenticator app, use Reset 2FA.'
                : user.totp_enrolled
                  ? 'Authenticator app is enrolled. Turning this off clears the authenticator and invalidates remembered devices.'
                  : 'When enabled, the user will set up an authenticator app at their next sign-in.'}
            </p>
          </div>

          {isRoleDowngrade && (
            <Alert
              role={undefined}
              className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)] [&>svg]:text-[var(--color-waiting-fg)] *:data-[slot=alert-description]:text-[var(--color-waiting-fg)]"
            >
              <AlertTriangle aria-hidden="true" focusable="false" />
              <AlertDescription>
                {isSelf
                  ? 'Downgrading your own role will immediately revoke your active sessions and sign you out.'
                  : "Downgrading this user's role will immediately revoke their active sessions."}
              </AlertDescription>
            </Alert>
          )}

          <DialogFooter className="pt-1">
            <Button type="button" variant="outline" disabled={isSubmitting} onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" className="min-w-28" disabled={isSubmitting}>
              {isSubmitting ? 'Saving...' : 'Save Changes'}
            </Button>
          </DialogFooter>
        </form>
      )}
    </UserDialogFrame>
  );
}

/** Props for {@link ToggleUserActiveDialog}. */
export interface ToggleUserActiveDialogProps {
  /** Whether the Activate/Deactivate confirmation dialog is currently open. */
  open: boolean;
  /** Target user record whose active state will be toggled, or `null` when closed. */
  user: ManagedUserRecord | null;
  /** Signed-in admin user ID for self-deactivation detection. */
  currentUserId: string;
  /** Called to close the modal dialog. */
  onClose: () => void;
  /**
   * Called after `PATCH /api/v1/users/{id}` succeeds.
   * `sessionRevokedForSelf` is `true` when the signed-in admin deactivated their own account.
   */
  onUpdated: (user: ManagedUserRecord, sessionRevokedForSelf: boolean) => void;
}

/**
 * Accessible confirmation `AlertDialog` for activating or deactivating a user account
 * via `PATCH /api/v1/users/{id}` (`{ is_active }`), retaining errors inline and preventing
 * dismissal while a request is in flight.
 */
export function ToggleUserActiveDialog({
  open,
  user,
  currentUserId,
  onClose,
  onUpdated,
}: ToggleUserActiveDialogProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const prevOpenUserKeyRef = useRef<string | null>(null);

  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const activeUserKey = open && user ? `${user.id}:${String(user.is_active)}` : null;
  const submissionGuard = useDialogSubmissionGuard(activeUserKey);
  useEffect(() => {
    if (!activeUserKey) {
      setIsSubmitting(false);
    } else if (prevOpenUserKeyRef.current !== activeUserKey) {
      setSubmitError(null);
      setIsSubmitting(false);
    }
    prevOpenUserKeyRef.current = activeUserKey;
  }, [activeUserKey]);

  const targetActive = user ? !user.is_active : false;
  const isSelf = Boolean(user && user.id === currentUserId);
  const title = targetActive ? 'Activate User' : 'Deactivate User';

  async function handleConfirm() {
    if (!user || isSubmitting) {
      return;
    }
    const isCurrentSubmission = submissionGuard.begin();
    setIsSubmitting(true);
    setSubmitError(null);
    try {
      const updated = await apiFetch<ManagedUserRecord>(
        `/api/v1/users/${encodeURIComponent(user.id)}`,
        {
          method: 'PATCH',
          body: JSON.stringify({ is_active: targetActive }),
        },
      );
      if (!isCurrentSubmission()) {
        return;
      }
      const sessionRevokedForSelf = isSelf && !updated.is_active;
      onUpdated(updated, sessionRevokedForSelf);
      onClose();
    } catch (error) {
      if (!isCurrentSubmission()) {
        return;
      }
      setSubmitError(
        formatMutationError(
          error,
          targetActive ? 'Unable to activate user.' : 'Unable to deactivate user.',
        ),
      );
    } finally {
      if (isCurrentSubmission()) {
        setIsSubmitting(false);
      }
    }
  }

  return (
    <AlertDialog
      open={open && user !== null}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !isSubmitting) {
          onClose();
        }
      }}
    >
      <AlertDialogContent
        className="sm:max-w-[32rem]"
        onOpenAutoFocus={(event) => {
          if (cancelBtnRef.current) {
            event.preventDefault();
            cancelBtnRef.current.focus();
          }
        }}
        onEscapeKeyDown={(event) => {
          if (isSubmitting) {
            event.preventDefault();
          }
        }}
      >
        {user && (
          <>
            <AlertDialogHeader className="text-start">
              <AlertDialogTitle>{title}</AlertDialogTitle>
              <AlertDialogDescription className="text-foreground">
                {targetActive ? (
                  <>
                    Are you sure you want to activate <strong>{user.display_name}</strong> (
                    {user.email})? Activating this account restores sign-in access with the{' '}
                    {USER_ROLE_LABELS[user.role]} role.
                  </>
                ) : (
                  <>
                    Are you sure you want to deactivate <strong>{user.display_name}</strong> (
                    {user.email})?
                  </>
                )}
              </AlertDialogDescription>
            </AlertDialogHeader>

            {submitError && (
              <Alert variant="destructive">
                <AlertCircle aria-hidden="true" focusable="false" />
                <AlertDescription>{submitError}</AlertDescription>
              </Alert>
            )}

            {!targetActive && (
              <Alert
                role={undefined}
                className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)] [&>svg]:text-[var(--color-waiting-fg)] *:data-[slot=alert-description]:text-[var(--color-waiting-fg)]"
              >
                <AlertTriangle aria-hidden="true" focusable="false" />
                <AlertDescription>
                  Deactivating this account blocks sign-in and immediately revokes all active
                  sessions.
                  {isSelf ? ' You will be signed out immediately.' : ''}
                </AlertDescription>
              </Alert>
            )}

            <AlertDialogFooter className="pt-1">
              <AlertDialogCancel ref={cancelBtnRef} type="button" disabled={isSubmitting}>
                Cancel
              </AlertDialogCancel>
              <AlertDialogAction
                type="button"
                disabled={isSubmitting}
                className={cn(
                  'min-w-32',
                  !targetActive && buttonVariants({ variant: 'destructive' }),
                )}
                onClick={(event) => {
                  event.preventDefault();
                  void handleConfirm();
                }}
              >
                {targetActive
                  ? isSubmitting
                    ? 'Activating...'
                    : 'Activate User'
                  : isSubmitting
                    ? 'Deactivating...'
                    : 'Deactivate User'}
              </AlertDialogAction>
            </AlertDialogFooter>
          </>
        )}
      </AlertDialogContent>
    </AlertDialog>
  );
}

/** Props for {@link ResetPasswordDialog}. */
export interface ResetPasswordDialogProps {
  /** Whether the Reset Password modal dialog is currently open. */
  open: boolean;
  /** Target user record whose password will be reset, or `null` when closed. */
  user: ManagedUserRecord | null;
  /** Signed-in admin user ID for self-reset session revocation detection. */
  currentUserId: string;
  /** Called to close the modal dialog. */
  onClose: () => void;
  /**
   * Called after `POST /api/v1/users/{id}/reset-password` succeeds.
   * `sessionRevokedForSelf` is `true` when the signed-in admin reset their own password.
   */
  onResetComplete: (user: ManagedUserRecord, sessionRevokedForSelf: boolean) => void;
}

/**
 * Accessible modal dialog for resetting a user's password via
 * `POST /api/v1/users/{id}/reset-password` with matching confirmation validation.
 */
export function ResetPasswordDialog({
  open,
  user,
  currentUserId,
  onClose,
  onResetComplete,
}: ResetPasswordDialogProps) {
  const idPrefix = useId();
  const newPasswordRef = useRef<HTMLInputElement | null>(null);
  const confirmPasswordRef = useRef<HTMLInputElement | null>(null);
  const prevOpenUserKeyRef = useRef<string | null>(null);

  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);

  const [newPasswordError, setNewPasswordError] = useState<string | null>(null);
  const [confirmPasswordError, setConfirmPasswordError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const activeUserKey = open && user ? user.id : null;
  const submissionGuard = useDialogSubmissionGuard(activeUserKey);
  useEffect(() => {
    if (!activeUserKey) {
      setIsSubmitting(false);
    } else if (prevOpenUserKeyRef.current !== activeUserKey) {
      setNewPassword('');
      setConfirmPassword('');
      setShowPassword(false);
      setNewPasswordError(null);
      setConfirmPasswordError(null);
      setSubmitError(null);
      setIsSubmitting(false);
    }
    prevOpenUserKeyRef.current = activeUserKey;
  }, [activeUserKey]);

  const isSelf = Boolean(user && user.id === currentUserId);
  const newPasswordInputId = `${idPrefix}-new-password`;
  const confirmPasswordInputId = `${idPrefix}-confirm-password`;

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!user || isSubmitting) {
      return;
    }

    const nextNewError = validateNewPassword(newPassword);
    const nextConfirmError = validateConfirmPassword(newPassword, confirmPassword);

    setNewPasswordError(nextNewError);
    setConfirmPasswordError(nextConfirmError);
    setSubmitError(null);

    if (nextNewError) {
      newPasswordRef.current?.focus();
      return;
    }
    if (nextConfirmError) {
      confirmPasswordRef.current?.focus();
      return;
    }

    const isCurrentSubmission = submissionGuard.begin();
    setIsSubmitting(true);
    try {
      await apiFetch<void>(`/api/v1/users/${encodeURIComponent(user.id)}/reset-password`, {
        method: 'POST',
        body: JSON.stringify({ password: newPassword }),
      });
      if (!isCurrentSubmission()) {
        return;
      }
      onResetComplete(user, isSelf);
      onClose();
    } catch (error) {
      if (!isCurrentSubmission()) {
        return;
      }
      setSubmitError(formatMutationError(error, 'Unable to reset password.'));
    } finally {
      if (isCurrentSubmission()) {
        setIsSubmitting(false);
      }
    }
  }

  return (
    <UserDialogFrame
      open={open && user !== null}
      busy={isSubmitting}
      title="Reset Password"
      description={
        user
          ? `Set a new password for ${user.display_name} (${user.email}). Active sessions for this user will be revoked immediately.`
          : 'Set a new password for this user.'
      }
      initialFocusRef={newPasswordRef}
      onClose={onClose}
    >
      {user && (
        <form onSubmit={(event) => void handleSubmit(event)} className="flex flex-col gap-4" noValidate>
          {submitError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{submitError}</AlertDescription>
            </Alert>
          )}

          {isSelf && (
            <Alert
              role={undefined}
              className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)] [&>svg]:text-[var(--color-waiting-fg)] *:data-[slot=alert-description]:text-[var(--color-waiting-fg)]"
            >
              <AlertTriangle aria-hidden="true" focusable="false" />
              <AlertDescription>
                Resetting your own password will immediately sign you out.
              </AlertDescription>
            </Alert>
          )}

          <PasswordInputWithToggle
            id={newPasswordInputId}
            label="New Password"
            value={newPassword}
            showPassword={showPassword}
            onToggleShowPassword={() => setShowPassword((prev) => !prev)}
            controlsIds={`${newPasswordInputId} ${confirmPasswordInputId}`}
            hint={`Minimum ${MIN_PASSWORD_CHARS} characters (maximum ${MAX_PASSWORD_BYTES} bytes).`}
            error={newPasswordError}
            inputRef={newPasswordRef}
            onChange={(nextValue) => {
              setNewPassword(nextValue);
              setSubmitError(null);
              if (newPasswordError && !validateNewPassword(nextValue)) {
                setNewPasswordError(null);
              }
              if (confirmPasswordError && !validateConfirmPassword(nextValue, confirmPassword)) {
                setConfirmPasswordError(null);
              }
            }}
            onBlur={() => {
              if (newPassword.length > 0 || newPasswordError !== null) {
                setNewPasswordError(validateNewPassword(newPassword));
              }
            }}
          />

          <PasswordInputWithToggle
            id={confirmPasswordInputId}
            label="Confirm Password"
            value={confirmPassword}
            showPassword={showPassword}
            error={confirmPasswordError}
            inputRef={confirmPasswordRef}
            onChange={(nextValue) => {
              setConfirmPassword(nextValue);
              setSubmitError(null);
              if (confirmPasswordError && !validateConfirmPassword(newPassword, nextValue)) {
                setConfirmPasswordError(null);
              }
            }}
            onBlur={() => {
              if (confirmPassword.length > 0 || confirmPasswordError !== null) {
                setConfirmPasswordError(validateConfirmPassword(newPassword, confirmPassword));
              }
            }}
          />

          <DialogFooter className="pt-1">
            <Button type="button" variant="outline" disabled={isSubmitting} onClick={onClose}>
              Cancel
            </Button>
            <Button type="submit" className="min-w-28" disabled={isSubmitting}>
              {isSubmitting ? 'Resetting...' : 'Reset Password'}
            </Button>
          </DialogFooter>
        </form>
      )}
    </UserDialogFrame>
  );
}

/** Props for {@link ResetTotpDialog}. */
export interface ResetTotpDialogProps {
  /** Whether the Reset 2FA confirmation dialog is currently open. */
  open: boolean;
  /** Target user record whose enrolled authenticator will be reset, or `null` when closed. */
  user: ManagedUserRecord | null;
  /** Signed-in admin user ID for self-revocation warning and detection. */
  currentUserId: string;
  /** Called to close the confirmation dialog. */
  onClose: () => void;
  /**
   * Called after `POST /api/v1/users/{id}/reset-totp` succeeds.
   * `sessionRevokedForSelf` is `true` when the signed-in admin reset their own authenticator.
   */
  onResetComplete: (user: ManagedUserRecord, sessionRevokedForSelf: boolean) => void;
}

/**
 * Accessible confirmation `AlertDialog` for resetting a user's enrolled authenticator app
 * via `POST /api/v1/users/{id}/reset-totp`, revoking active sessions and remembered devices.
 */
export function ResetTotpDialog({
  open,
  user,
  currentUserId,
  onClose,
  onResetComplete,
}: ResetTotpDialogProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const prevOpenUserKeyRef = useRef<string | null>(null);

  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const activeUserKey = open && user ? user.id : null;
  const submissionGuard = useDialogSubmissionGuard(activeUserKey);
  useEffect(() => {
    if (!activeUserKey) {
      setIsSubmitting(false);
    } else if (prevOpenUserKeyRef.current !== activeUserKey) {
      setSubmitError(null);
      setIsSubmitting(false);
    }
    prevOpenUserKeyRef.current = activeUserKey;
  }, [activeUserKey]);

  const isSelf = Boolean(user && user.id === currentUserId);

  async function handleConfirm() {
    if (!user || isSubmitting) {
      return;
    }
    const isCurrentSubmission = submissionGuard.begin();
    setIsSubmitting(true);
    setSubmitError(null);
    try {
      const updated = await resetUserTotp(user.id);
      if (!isCurrentSubmission()) {
        return;
      }
      onResetComplete(updated, isSelf);
      onClose();
    } catch (error) {
      if (!isCurrentSubmission()) {
        return;
      }
      setSubmitError(formatMutationError(error, 'Unable to reset 2FA.'));
    } finally {
      if (isCurrentSubmission()) {
        setIsSubmitting(false);
      }
    }
  }

  return (
    <AlertDialog
      open={open && user !== null}
      onOpenChange={(nextOpen) => {
        if (!nextOpen && !isSubmitting) {
          onClose();
        }
      }}
    >
      <AlertDialogContent
        className="sm:max-w-[32rem]"
        onOpenAutoFocus={(event) => {
          if (cancelBtnRef.current) {
            event.preventDefault();
            cancelBtnRef.current.focus();
          }
        }}
        onEscapeKeyDown={(event) => {
          if (isSubmitting) {
            event.preventDefault();
          }
        }}
      >
        {user && (
          <>
            <AlertDialogHeader className="text-start">
              <AlertDialogTitle>Reset 2FA for {user.display_name}?</AlertDialogTitle>
              <AlertDialogDescription className="text-foreground">
                Their registered authenticator app and remembered devices will be cleared,{' '}
                <strong>all active sessions will be signed out immediately</strong>, and they will
                need to scan a new QR code at their next sign-in.
              </AlertDialogDescription>
            </AlertDialogHeader>

            {submitError && (
              <Alert variant="destructive">
                <AlertCircle aria-hidden="true" focusable="false" />
                <AlertDescription>{submitError}</AlertDescription>
              </Alert>
            )}

            {isSelf && (
              <Alert
                role={undefined}
                className="border-[var(--color-waiting-border)] bg-[var(--color-waiting-bg)] text-[var(--color-waiting-fg)] [&>svg]:text-[var(--color-waiting-fg)] *:data-[slot=alert-description]:text-[var(--color-waiting-fg)]"
              >
                <AlertTriangle aria-hidden="true" focusable="false" />
                <AlertDescription>
                  This is your own account — you will be signed out immediately.
                </AlertDescription>
              </Alert>
            )}

            <AlertDialogFooter className="pt-1">
              <AlertDialogCancel ref={cancelBtnRef} type="button" disabled={isSubmitting}>
                Cancel
              </AlertDialogCancel>
              <AlertDialogAction
                type="button"
                disabled={isSubmitting}
                className={cn('min-w-28', buttonVariants({ variant: 'destructive' }))}
                onClick={(event) => {
                  event.preventDefault();
                  void handleConfirm();
                }}
              >
                {isSubmitting ? 'Resetting...' : 'Reset 2FA'}
              </AlertDialogAction>
            </AlertDialogFooter>
          </>
        )}
      </AlertDialogContent>
    </AlertDialog>
  );
}
