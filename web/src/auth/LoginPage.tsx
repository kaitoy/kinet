import { type FormEvent, useEffect, useRef, useState } from 'react';
import { KineticLogoMark, ThemeToggle } from '../shared/DesignPrimitives';
import { ApiClientError } from '../shared/api';
import { useAuth } from './AuthContext';

/**
 * Unauthenticated sign-in view adopting the calm `portal` workspace sub-theme.
 */
export default function LoginPage() {
  const { login } = useAuth();
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [emailError, setEmailError] = useState<string | null>(null);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);

  const emailRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    document.title = 'Sign In | kinet';
  }, []);

  function validateEmailField(value: string): string | null {
    const trimmed = value.trim();
    if (!trimmed) {
      return 'Enter your email address.';
    }
    if (!trimmed.includes('@') || /\s/.test(trimmed)) {
      return 'Enter a valid email address.';
    }
    return null;
  }

  function validatePasswordField(value: string): string | null {
    if (!value) {
      return 'Enter your password.';
    }
    return null;
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (isSubmitting) {
      return;
    }

    const nextEmailError = validateEmailField(email);
    const nextPasswordError = validatePasswordField(password);
    setEmailError(nextEmailError);
    setPasswordError(nextPasswordError);
    setSubmitError(null);

    if (nextEmailError) {
      emailRef.current?.focus();
      return;
    }
    if (nextPasswordError) {
      passwordRef.current?.focus();
      return;
    }

    setIsSubmitting(true);
    try {
      await login(email.trim(), password);
    } catch (error) {
      if (error instanceof ApiClientError) {
        if (error.status === 401) {
          setSubmitError('Invalid email or password.');
        } else if (error.status === 403) {
          setSubmitError('Your account is inactive. Contact an administrator.');
        } else {
          setSubmitError(error.message);
        }
      } else {
        setSubmitError('Unable to sign in right now. Please try again.');
      }
    } finally {
      setIsSubmitting(false);
    }
  }

  return (
    <main className="auth-layout" data-workspace="portal">
      <div className="auth-theme-bar">
        <ThemeToggle />
      </div>
      <section className="auth-card" aria-labelledby="login-heading">
        <div className="auth-brand">
          <KineticLogoMark size={28} />
          <span className="kinet-wordmark">kinet</span>
        </div>
        <h1 id="login-heading" className="auth-heading">
          Sign in
        </h1>
        <p className="auth-subtitle">Use your kinet email and password to continue.</p>

        {submitError && (
          <div role="alert" className="form-alert">
            {submitError}
          </div>
        )}

        <form method="post" aria-labelledby="login-heading" onSubmit={handleSubmit} noValidate>
          <div className="field-group">
            <label htmlFor="login-email" className="field-label">
              Email
            </label>
            <input
              ref={emailRef}
              id="login-email"
              name="email"
              type="email"
              inputMode="email"
              autoComplete="username"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              enterKeyHint="next"
              required
              aria-invalid={emailError ? 'true' : undefined}
              aria-describedby={emailError ? 'login-email-error' : undefined}
              className="field-input"
              value={email}
              onChange={(event) => {
                const nextValue = event.target.value;
                setEmail(nextValue);
                setSubmitError(null);
                if (emailError && !validateEmailField(nextValue)) {
                  setEmailError(null);
                }
              }}
              onBlur={() => {
                if (email.length > 0) {
                  setEmailError(validateEmailField(email));
                }
              }}
            />
            {emailError && (
              <span id="login-email-error" className="field-error">
                {emailError}
              </span>
            )}
          </div>

          <div className="field-group">
            <div className="field-header">
              <label htmlFor="login-password" className="field-label">
                Password
              </label>
              <button
                type="button"
                className="btn-inline-toggle"
                aria-pressed={showPassword}
                aria-controls="login-password"
                onClick={() => setShowPassword((prev) => !prev)}
              >
                {showPassword ? 'Hide password' : 'Show password'}
              </button>
            </div>
            <input
              ref={passwordRef}
              id="login-password"
              name="password"
              type={showPassword ? 'text' : 'password'}
              autoComplete="current-password"
              enterKeyHint="done"
              required
              aria-invalid={passwordError ? 'true' : undefined}
              aria-describedby={passwordError ? 'login-password-error' : undefined}
              className="field-input"
              value={password}
              onChange={(event) => {
                const nextValue = event.target.value;
                setPassword(nextValue);
                setSubmitError(null);
                if (passwordError && !validatePasswordField(nextValue)) {
                  setPasswordError(null);
                }
              }}
              onBlur={() => {
                if (password.length > 0) {
                  setPasswordError(validatePasswordField(password));
                }
              }}
            />
            {passwordError && (
              <span id="login-password-error" className="field-error">
                {passwordError}
              </span>
            )}
          </div>

          <button type="submit" className="btn btn-primary" disabled={isSubmitting}>
            {isSubmitting ? 'Signing in...' : 'Sign In'}
          </button>
        </form>
      </section>
    </main>
  );
}
