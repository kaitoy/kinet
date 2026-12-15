import { type FormEvent, type ReactNode, type RefObject, useEffect, useId, useRef, useState } from 'react';
import { ApiClientError, apiFetch } from '../../shared/api';
import {
  USER_ROLES,
  USER_ROLE_LABELS,
  type ManagedUserRecord,
  type UserRole,
} from '../../shared/types';
import { syncModalDialogOpen } from '../ticketFieldMeta';

const MIN_PASSWORD_CHARS = 8;
const MAX_PASSWORD_BYTES = 1024;
const MAX_DISPLAY_NAME_CHARS = 200;

const ROLE_PRIVILEGE_RANK: Record<UserRole, number> = {
  requester: 0,
  operator: 1,
  admin: 2,
};

const utf8Encoder = new TextEncoder();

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

function validateNewPassword(password: string): string | null {
  if (!password) {
    return 'Password is required.';
  }
  if (Array.from(password).length < MIN_PASSWORD_CHARS) {
    return `Password must be at least ${MIN_PASSWORD_CHARS} characters.`;
  }
  if (utf8Encoder.encode(password).length > MAX_PASSWORD_BYTES) {
    return `Password must be at most ${MAX_PASSWORD_BYTES} bytes.`;
  }
  return null;
}

function validateConfirmPassword(password: string, confirm: string): string | null {
  if (!confirm) {
    return 'Please confirm the new password.';
  }
  if (confirm !== password) {
    return 'Passwords do not match.';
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

function joinDescribedBy(...ids: Array<string | null | undefined | false>): string | undefined {
  const filtered = ids.filter((id): id is string => Boolean(id));
  return filtered.length > 0 ? filtered.join(' ') : undefined;
}

interface UserDialogFrameProps {
  open: boolean;
  busy?: boolean;
  title: string;
  onClose: () => void;
  children: ReactNode;
}

function UserDialogFrame({
  open,
  busy = false,
  title,
  onClose,
  children,
}: UserDialogFrameProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const headingId = useId();

  useEffect(() => {
    syncModalDialogOpen(dialogRef.current, open);
  }, [open]);

  useEffect(() => {
    if (
      !open ||
      (typeof HTMLDialogElement !== 'undefined' &&
        typeof HTMLDialogElement.prototype.showModal === 'function')
    ) {
      return;
    }
    const handleEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        if (!busy) {
          onClose();
        }
      }
    };
    window.addEventListener('keydown', handleEscape);
    return () => window.removeEventListener('keydown', handleEscape);
  }, [open, busy, onClose]);

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={headingId}
      className="ops-dialog ops-user-dialog"
      onCancel={(event) => {
        if (busy) {
          event.preventDefault();
        }
      }}
      onClose={() => {
        if (dialogRef.current) {
          dialogRef.current.returnValue = '';
        }
        if (open && !busy) {
          onClose();
        }
      }}
    >
      {open && (
        <div className="ops-dialog-form">
          <div className="ops-dialog-header">
            <h1 id={headingId} className="ops-dialog-title">
              {title}
            </h1>
            <button
              type="button"
              className="btn btn-secondary ops-btn-compact"
              disabled={busy}
              onClick={onClose}
            >
              Close
            </button>
          </div>
          {children}
        </div>
      )}
    </dialog>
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

interface PasswordInputWithToggleProps {
  id: string;
  label: string;
  value: string;
  showPassword: boolean;
  onToggleShowPassword?: () => void;
  controlsIds?: string;
  hint?: string;
  error: string | null;
  autoFocus?: boolean;
  inputRef?: RefObject<HTMLInputElement | null>;
  onChange: (value: string) => void;
  onBlur: () => void;
}

function PasswordInputWithToggle({
  id,
  label,
  value,
  showPassword,
  onToggleShowPassword,
  controlsIds,
  hint,
  error,
  autoFocus = false,
  inputRef,
  onChange,
  onBlur,
}: PasswordInputWithToggleProps) {
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const toggleWarningId = `${id}-toggle-warning`;

  return (
    <div className="ops-field">
      <div className="field-header">
        <label htmlFor={id} className="ops-field-label">
          {label}
          <span className="ops-required-mark" aria-hidden="true">
            {' '}
            *
          </span>
        </label>
        {onToggleShowPassword && (
          <>
            <button
              type="button"
              className="btn-inline-toggle"
              aria-pressed={showPassword}
              aria-controls={controlsIds ?? id}
              aria-describedby={toggleWarningId}
              onClick={onToggleShowPassword}
            >
              {showPassword ? 'Hide password' : 'Show password'}
            </button>
            <span id={toggleWarningId} className="visually-hidden">
              Warning: this will display your password on the screen.
            </span>
          </>
        )}
      </div>
      {hint && (
        <span id={hintId} className="ops-field-hint">
          {hint}
        </span>
      )}
      <input
        ref={inputRef}
        id={id}
        name={id}
        type={showPassword ? 'text' : 'password'}
        autoComplete="new-password"
        minLength={MIN_PASSWORD_CHARS}
        required
        autoFocus={autoFocus}
        aria-invalid={error ? 'true' : 'false'}
        aria-describedby={joinDescribedBy(hint ? hintId : null, error ? errorId : null)}
        className="ops-input"
        value={value}
        onChange={(event) => onChange(event.target.value)}
        onBlur={onBlur}
      />
      {error && (
        <span id={errorId} className="field-error">
          {error}
        </span>
      )}
    </div>
  );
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
      setPassword('');
      setShowPassword(false);
      setDisplayNameError(null);
      setEmailError(null);
      setPasswordError(null);
      setSubmitError(null);
      setIsSubmitting(false);
      requestAnimationFrame(() => displayNameRef.current?.focus());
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
    <UserDialogFrame open={open} busy={isSubmitting} title="New User" onClose={onClose}>
      <form onSubmit={(event) => void handleSubmit(event)} className="ops-dialog-form" noValidate>
        {submitError && (
          <div role="alert" className="form-alert">
            {submitError}
          </div>
        )}

        <div className="ops-field">
          <label htmlFor={`${idPrefix}-display-name`} className="ops-field-label">
            Display Name
            <span className="ops-required-mark" aria-hidden="true">
              {' '}
              *
            </span>
          </label>
          <input
            ref={displayNameRef}
            id={`${idPrefix}-display-name`}
            name="display_name"
            type="text"
            required
            maxLength={MAX_DISPLAY_NAME_CHARS}
            autoComplete="off"
            autoFocus
            aria-invalid={displayNameError ? 'true' : 'false'}
            aria-describedby={displayNameError ? `${idPrefix}-display-name-error` : undefined}
            className="ops-input"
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
            <span id={`${idPrefix}-display-name-error`} className="field-error">
              {displayNameError}
            </span>
          )}
        </div>

        <div className="ops-field">
          <label htmlFor={`${idPrefix}-email`} className="ops-field-label">
            Email
            <span className="ops-required-mark" aria-hidden="true">
              {' '}
              *
            </span>
          </label>
          <input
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
            className="ops-input"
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
            <span id={`${idPrefix}-email-error`} className="field-error">
              {emailError}
            </span>
          )}
        </div>

        <div className="ops-field">
          <label htmlFor={`${idPrefix}-role`} className="ops-field-label">
            Role
          </label>
          <select
            id={`${idPrefix}-role`}
            name="role"
            className="ops-input"
            value={role}
            onChange={(event) => setRole(event.target.value as UserRole)}
          >
            {USER_ROLES.map((item) => (
              <option key={item} value={item}>
                {USER_ROLE_LABELS[item]}
              </option>
            ))}
          </select>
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

        <div className="ops-dialog-actions">
          <button
            type="button"
            className="btn btn-secondary"
            disabled={isSubmitting}
            onClick={onClose}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary btn-submit-stable"
            disabled={isSubmitting}
          >
            {isSubmitting ? 'Creating...' : 'Create User'}
          </button>
        </div>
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
  /** Called to close the modal dialog. */
  onClose: () => void;
  /**
   * Called after `PATCH /api/v1/users/{id}` succeeds.
   * `sessionRevokedForSelf` is `true` when the signed-in admin downgraded their own role.
   */
  onUpdated: (user: ManagedUserRecord, sessionRevokedForSelf: boolean) => void;
}

/**
 * Accessible modal dialog for editing a user's display name, email, or role via
 * `PATCH /api/v1/users/{id}`, surfacing role-downgrade warnings and conflict errors inline.
 */
export function EditUserDialog({
  open,
  user,
  currentUserId,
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
      setDisplayNameError(null);
      setEmailError(null);
      setSubmitError(null);
      setIsSubmitting(false);
      requestAnimationFrame(() => displayNameRef.current?.focus());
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

    if (Object.keys(patchPayload).length === 0) {
      onClose();
      return;
    }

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
      onClose={onClose}
    >
      {user && (
        <form onSubmit={(event) => void handleSubmit(event)} className="ops-dialog-form" noValidate>
          {submitError && (
            <div role="alert" className="form-alert">
              {submitError}
            </div>
          )}

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-display-name`} className="ops-field-label">
              Display Name
              <span className="ops-required-mark" aria-hidden="true">
                {' '}
                *
              </span>
            </label>
            <input
              ref={displayNameRef}
              id={`${idPrefix}-display-name`}
              name="display_name"
              type="text"
              required
              maxLength={MAX_DISPLAY_NAME_CHARS}
              autoComplete="off"
              autoFocus
              aria-invalid={displayNameError ? 'true' : 'false'}
              aria-describedby={displayNameError ? `${idPrefix}-display-name-error` : undefined}
              className="ops-input"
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
              <span id={`${idPrefix}-display-name-error`} className="field-error">
                {displayNameError}
              </span>
            )}
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-email`} className="ops-field-label">
              Email
              <span className="ops-required-mark" aria-hidden="true">
                {' '}
                *
              </span>
            </label>
            <input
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
              className="ops-input"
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
              <span id={`${idPrefix}-email-error`} className="field-error">
                {emailError}
              </span>
            )}
          </div>

          <div className="ops-field">
            <label htmlFor={`${idPrefix}-role`} className="ops-field-label">
              Role
            </label>
            <select
              id={`${idPrefix}-role`}
              name="role"
              className="ops-input"
              value={role}
              onChange={(event) => {
                setRole(event.target.value as UserRole);
                setSubmitError(null);
              }}
            >
              {USER_ROLES.map((item) => (
                <option key={item} value={item}>
                  {USER_ROLE_LABELS[item]}
                </option>
              ))}
            </select>
          </div>

          {isRoleDowngrade && (
            <p className="ops-dialog-warning">
              {isSelf
                ? 'Downgrading your own role will immediately revoke your active sessions and sign you out.'
                : "Downgrading this user's role will immediately revoke their active sessions."}
            </p>
          )}

          <div className="ops-dialog-actions">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={isSubmitting}
              onClick={onClose}
            >
              Cancel
            </button>
            <button
              type="submit"
              className="btn btn-primary btn-submit-stable"
              disabled={isSubmitting}
            >
              {isSubmitting ? 'Saving...' : 'Save Changes'}
            </button>
          </div>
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
 * Accessible confirmation dialog for activating or deactivating a user account
 * via `PATCH /api/v1/users/{id}` (`{ is_active }`).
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
      requestAnimationFrame(() => cancelBtnRef.current?.focus());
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
    <UserDialogFrame open={open && user !== null} busy={isSubmitting} title={title} onClose={onClose}>
      {user && (
        <div className="ops-dialog-form">
          {submitError && (
            <div role="alert" className="form-alert">
              {submitError}
            </div>
          )}

          {targetActive ? (
            <p>
              Are you sure you want to activate <strong>{user.display_name}</strong> ({user.email})?
              Activating this account restores sign-in access with the{' '}
              {USER_ROLE_LABELS[user.role]} role.
            </p>
          ) : (
            <>
              <p>
                Are you sure you want to deactivate <strong>{user.display_name}</strong> (
                {user.email})?
              </p>
              <p className="ops-dialog-warning">
                Deactivating this account blocks sign-in and immediately revokes all active
                sessions.
                {isSelf ? ' You will be signed out immediately.' : ''}
              </p>
            </>
          )}

          <div className="ops-dialog-actions">
            <button
              ref={cancelBtnRef}
              type="button"
              className="btn btn-secondary"
              autoFocus
              disabled={isSubmitting}
              onClick={onClose}
            >
              Cancel
            </button>
            <button
              type="button"
              className={`btn btn-submit-stable ${targetActive ? 'btn-primary' : 'ops-btn-danger'}`}
              disabled={isSubmitting}
              onClick={() => void handleConfirm()}
            >
              {targetActive
                ? isSubmitting
                  ? 'Activating...'
                  : 'Activate User'
                : isSubmitting
                  ? 'Deactivating...'
                  : 'Deactivate User'}
            </button>
          </div>
        </div>
      )}
    </UserDialogFrame>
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
      requestAnimationFrame(() => newPasswordRef.current?.focus());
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
      onClose={onClose}
    >
      {user && (
        <form onSubmit={(event) => void handleSubmit(event)} className="ops-dialog-form" noValidate>
          {submitError && (
            <div role="alert" className="form-alert">
              {submitError}
            </div>
          )}

          <p className="ops-muted">
            Set a new password for <strong>{user.display_name}</strong> ({user.email}). Active
            sessions for this user will be revoked immediately.
          </p>

          {isSelf && (
            <p className="ops-dialog-warning">
              Resetting your own password will immediately sign you out.
            </p>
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
            autoFocus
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

          <div className="ops-dialog-actions">
            <button
              type="button"
              className="btn btn-secondary"
              disabled={isSubmitting}
              onClick={onClose}
            >
              Cancel
            </button>
            <button
              type="submit"
              className="btn btn-primary btn-submit-stable"
              disabled={isSubmitting}
            >
              {isSubmitting ? 'Resetting...' : 'Reset Password'}
            </button>
          </div>
        </form>
      )}
    </UserDialogFrame>
  );
}
