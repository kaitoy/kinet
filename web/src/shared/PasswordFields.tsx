import { Eye, EyeOff } from 'lucide-react';
import { type RefObject } from 'react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';

/** Minimum password length in characters. */
export const MIN_PASSWORD_CHARS = 12;
/** Maximum password length in UTF-8 bytes. */
export const MAX_PASSWORD_BYTES = 1024;

const utf8Encoder = new TextEncoder();

/** Returns why a new password is unacceptable, or `null`. Mirrors the limits of the API. */
export function validateNewPassword(password: string): string | null {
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

/** Returns why the repeated password is unacceptable, or `null`. */
export function validateConfirmPassword(password: string, confirm: string): string | null {
  if (!confirm) {
    return 'Please confirm the new password.';
  }
  if (confirm !== password) {
    return 'Passwords do not match.';
  }
  return null;
}

/** Joins element ids for `aria-describedby`, or returns `undefined` when there are none. */
function joinDescribedBy(...ids: Array<string | null | undefined | false>): string | undefined {
  const filtered = ids.filter((id): id is string => Boolean(id));
  return filtered.length > 0 ? filtered.join(' ') : undefined;
}

/** Props for {@link PasswordInputWithToggle}. */
export interface PasswordInputWithToggleProps {
  id: string;
  label: string;
  value: string;
  /** Defaults to `new-password`. */
  autoComplete?: 'current-password' | 'new-password';
  showPassword: boolean;
  onToggleShowPassword?: () => void;
  controlsIds?: string;
  hint?: string;
  error: string | null;
  inputRef?: RefObject<HTMLInputElement | null>;
  onChange: (value: string) => void;
  onBlur?: () => void;
}

/** Labelled password input with inline error, optional hint, and optional show/hide toggle. */
export function PasswordInputWithToggle({
  id,
  label,
  value,
  autoComplete = 'new-password',
  showPassword,
  onToggleShowPassword,
  controlsIds,
  hint,
  error,
  inputRef,
  onChange,
  onBlur,
}: PasswordInputWithToggleProps) {
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const toggleWarningId = `${id}-toggle-warning`;

  return (
    <div className="flex flex-col gap-1.5">
      <Label
        htmlFor={id}
        className="gap-1 text-[0.78125rem] font-semibold text-muted-foreground"
      >
        <span>{label}</span>
        <span className="text-[var(--color-critical-fg)]" aria-hidden="true">
          *
        </span>
      </Label>
      {hint && (
        <p id={hintId} className="text-xs text-muted-foreground">
          {hint}
        </p>
      )}
      <div className="relative">
        <Input
          ref={inputRef}
          id={id}
          name={id}
          type={showPassword ? 'text' : 'password'}
          autoComplete={autoComplete}
          minLength={autoComplete === 'new-password' ? MIN_PASSWORD_CHARS : undefined}
          required
          aria-invalid={error ? 'true' : 'false'}
          aria-describedby={joinDescribedBy(hint ? hintId : null, error ? errorId : null)}
          className={onToggleShowPassword ? 'pe-10' : undefined}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          onBlur={onBlur}
        />
        {onToggleShowPassword && (
          <>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={showPassword ? 'Hide password' : 'Show password'}
              aria-pressed={showPassword}
              aria-controls={controlsIds ?? id}
              aria-describedby={toggleWarningId}
              onClick={onToggleShowPassword}
              className="absolute inset-y-0 end-0 h-[var(--control-height)] w-[var(--control-height)] text-muted-foreground hover:bg-transparent hover:text-foreground"
            >
              {showPassword ? (
                <EyeOff className="size-4" aria-hidden="true" focusable="false" />
              ) : (
                <Eye className="size-4" aria-hidden="true" focusable="false" />
              )}
            </Button>
            <span id={toggleWarningId} className="sr-only">
              Warning: this will display your password on the screen.
            </span>
          </>
        )}
      </div>
      {error && (
        <p id={errorId} className="text-xs font-medium text-[var(--color-critical-fg)]">
          {error}
        </p>
      )}
    </div>
  );
}
