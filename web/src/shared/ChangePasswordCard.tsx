import { AlertCircle, CheckCircle2, KeyRound } from 'lucide-react';
import { type FormEvent, type JSX, useId, useRef, useState } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import {
  MIN_PASSWORD_CHARS,
  PasswordInputWithToggle,
  validateConfirmPassword,
  validateNewPassword,
} from './PasswordFields';
import { changePassword } from './api';
import { useAsyncAction } from './useAsyncAction';

/**
 * Self-service password change rendered inside {@link ProfileView}. Requires the current
 * password; on success this browser stays signed in and all other sessions end.
 */
export function ChangePasswordCard(): JSX.Element {
  const id = useId();
  const headingId = `${id}-heading`;
  const currentId = `${id}-current`;
  const nextId = `${id}-new`;
  const confirmId = `${id}-confirm`;
  const currentRef = useRef<HTMLInputElement | null>(null);
  const nextRef = useRef<HTMLInputElement | null>(null);
  const confirmRef = useRef<HTMLInputElement | null>(null);

  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [confirm, setConfirm] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [currentError, setCurrentError] = useState<string | null>(null);
  const [nextError, setNextError] = useState<string | null>(null);
  const [confirmError, setConfirmError] = useState<string | null>(null);
  const { run, pending: saving, error: submitError } = useAsyncAction();
  const [saved, setSaved] = useState(false);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving) {
      return;
    }
    const nextCurrentError = current ? null : 'Enter your current password.';
    const nextNextError = validateNewPassword(next);
    const nextConfirmError = validateConfirmPassword(next, confirm);
    setCurrentError(nextCurrentError);
    setNextError(nextNextError);
    setConfirmError(nextConfirmError);
    setSaved(false);
    if (nextCurrentError || nextNextError || nextConfirmError) {
      const invalidRef = nextCurrentError ? currentRef : nextNextError ? nextRef : confirmRef;
      invalidRef.current?.focus();
      return;
    }

    if (await run(() => changePassword(current, next), 'Unable to change password.')) {
      setCurrent('');
      setNext('');
      setConfirm('');
      setShowPassword(false);
      setSaved(true);
    }
  }

  return (
    <Card className="gap-4 py-5" aria-labelledby={headingId}>
      <CardHeader className="gap-1 px-5 py-0">
        <CardTitle className="flex items-center gap-2">
          <KeyRound className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" focusable="false" />
          <h3 id={headingId} className="text-base font-semibold text-foreground">
            Password
          </h3>
        </CardTitle>
        <CardDescription>
          Changing your password signs you out everywhere except in this browser.
        </CardDescription>
      </CardHeader>
      <CardContent className="px-5 py-0">
        <form
          onSubmit={(event) => void handleSubmit(event)}
          className="flex max-w-md flex-col gap-4"
          noValidate
        >
          {submitError && (
            <Alert variant="destructive">
              <AlertCircle aria-hidden="true" focusable="false" />
              <AlertDescription>{submitError}</AlertDescription>
            </Alert>
          )}
          {saved && (
            <Alert role="status">
              <CheckCircle2 aria-hidden="true" focusable="false" />
              <AlertDescription>
                Password changed. Other sessions were signed out.
              </AlertDescription>
            </Alert>
          )}
          <PasswordInputWithToggle
            id={currentId}
            label="Current password"
            autoComplete="current-password"
            value={current}
            showPassword={showPassword}
            onToggleShowPassword={() => setShowPassword((prev) => !prev)}
            controlsIds={`${currentId} ${nextId} ${confirmId}`}
            error={currentError}
            inputRef={currentRef}
            onChange={(value) => {
              setCurrent(value);
              setCurrentError(null);
            }}
          />
          <PasswordInputWithToggle
            id={nextId}
            label="New password"
            hint={`At least ${MIN_PASSWORD_CHARS} characters.`}
            value={next}
            showPassword={showPassword}
            error={nextError}
            inputRef={nextRef}
            onChange={(value) => {
              setNext(value);
              setNextError(null);
            }}
            onBlur={() => next && setNextError(validateNewPassword(next))}
          />
          <PasswordInputWithToggle
            id={confirmId}
            label="Confirm new password"
            value={confirm}
            showPassword={showPassword}
            error={confirmError}
            inputRef={confirmRef}
            onChange={(value) => {
              setConfirm(value);
              setConfirmError(null);
            }}
            onBlur={() => confirm && setConfirmError(validateConfirmPassword(next, confirm))}
          />
          <Button type="submit" disabled={saving} className="self-start">
            {saving ? 'Changing…' : 'Change password'}
          </Button>
        </form>
      </CardContent>
    </Card>
  );
}
