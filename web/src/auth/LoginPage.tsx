import { Eye, EyeOff } from 'lucide-react';
import { type FormEvent, useEffect, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { CardFooter } from '@/components/ui/card';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Separator } from '@/components/ui/separator';
import { ApiClientError } from '@/shared/api';
import { useWorkspaceTheme } from '@/shared/theme';
import { AuthCard, AuthLink } from './AuthCard';
import { useAuth } from './AuthContext';
import { readLastTenant } from './lastTenant';
import { useLoginOptions } from './useLoginOptions';

/** Public demo account credentials exposed by an opt-in `/demo.json` file. */
interface DemoAccount {
  label: string;
  email: string;
  password: string;
}

/** Validated payload returned by `/demo.json` in public demo deployments. */
interface DemoConfig {
  notice: string | null;
  accounts: DemoAccount[];
}

function parseDemoConfig(raw: unknown): DemoConfig | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return null;
  }
  const obj = raw as Record<string, unknown>;
  if (!Array.isArray(obj.accounts) || obj.accounts.length === 0) {
    return null;
  }

  const accounts: DemoAccount[] = [];
  for (const item of obj.accounts) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) {
      return null;
    }
    const entry = item as Record<string, unknown>;
    if (
      typeof entry.label !== 'string' ||
      typeof entry.email !== 'string' ||
      typeof entry.password !== 'string'
    ) {
      return null;
    }
    const label = entry.label.trim();
    const email = entry.email.trim();
    const password = entry.password;
    if (!label || !email || !password) {
      return null;
    }
    accounts.push({ label, email, password });
  }

  const notice =
    typeof obj.notice === 'string' && obj.notice.trim().length > 0 ? obj.notice.trim() : null;
  return { notice, accounts };
}

/**
 * Unauthenticated sign-in view adopting the calm `portal` workspace sub-theme.
 */
export default function LoginPage() {
  useWorkspaceTheme('portal');

  const { login } = useAuth();
  const loginOptions = useLoginOptions();
  const [tenant, setTenant] = useState(readLastTenant);
  /** Tenant fixed by the subdomain this page was opened at. */
  const hostTenant = loginOptions?.tenant ?? null;
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [emailError, setEmailError] = useState<string | null>(null);
  const [passwordError, setPasswordError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [demoConfig, setDemoConfig] = useState<DemoConfig | null>(null);

  const emailRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    document.title = 'Sign In | kinet';
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    fetch('/demo.json', { signal: controller.signal })
      .then(async (res) => {
        if (!res.ok) {
          return null;
        }
        const contentType = res.headers.get('content-type') ?? '';
        if (contentType && !contentType.includes('json')) {
          return null;
        }
        return parseDemoConfig(await res.json());
      })
      .then((parsed) => {
        if (parsed) {
          setDemoConfig(parsed);
        }
      })
      .catch(() => {
        // Ignore 404, abort, network, or JSON parse errors when not running in demo mode.
      });
    return () => controller.abort();
  }, []);

  function applyDemoAccount(account: DemoAccount) {
    setTenant('default');
    setEmail(account.email);
    setPassword(account.password);
    setEmailError(null);
    setPasswordError(null);
    setSubmitError(null);
  }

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
      await login(hostTenant ?? tenant.trim().toLowerCase(), email.trim(), password);
    } catch (error) {
      if (error instanceof ApiClientError) {
        if (error.status === 401) {
          setSubmitError('Invalid tenant, email, or password.');
        } else if (error.status === 403) {
          setSubmitError('Your account or tenant is inactive. Contact an administrator.');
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
    <AuthCard
      title="Sign in"
      description={
        hostTenant ? (
          <>
            Enter your email and password to continue to{' '}
            <strong className="font-semibold text-foreground">{hostTenant}</strong>.
          </>
        ) : (
          'Enter your tenant name, email, and password to continue.'
        )
      }
      error={submitError}
      footer={
        demoConfig && loginOptions && (!hostTenant || hostTenant === 'default') && (
          <>
            <Separator />
            <CardFooter className="block px-7 pt-0">
              <aside
                aria-label="Demo accounts"
                className="space-y-3 rounded-[var(--radius-control)] border border-border bg-muted p-3.5"
              >
                {demoConfig.notice && (
                  <p className="text-xs leading-relaxed text-muted-foreground">
                    {demoConfig.notice}
                  </p>
                )}
                <ul className="flex flex-col gap-2">
                  {demoConfig.accounts.map((account) => (
                    <li key={account.email} className="flex items-center justify-between gap-3">
                      <div className="flex min-w-0 flex-col">
                        <span className="text-sm font-semibold text-foreground">
                          {account.label}
                        </span>
                        <span className="break-all font-mono text-xs text-muted-foreground">
                          {account.email}
                        </span>
                      </div>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        aria-label={`Use ${account.label} demo account`}
                        onClick={() => applyDemoAccount(account)}
                      >
                        Use
                      </Button>
                    </li>
                  ))}
                </ul>
              </aside>
            </CardFooter>
          </>
        )
      }
    >
      <form
        method="post"
        aria-labelledby="auth-heading"
        onSubmit={handleSubmit}
        noValidate
        className="space-y-4"
      >
        {!hostTenant && (
          <div className="space-y-1.5">
            <Label htmlFor="login-tenant">Tenant</Label>
            <Input
              id="login-tenant"
              name="tenant"
              autoComplete="organization"
              spellCheck={false}
              autoCorrect="off"
              autoCapitalize="none"
              enterKeyHint="next"
              aria-describedby="login-tenant-hint"
              className="text-base"
              value={tenant}
              onChange={(event) => {
                setTenant(event.target.value);
                setSubmitError(null);
              }}
            />
            <p id="login-tenant-hint" className="text-xs text-muted-foreground">
              Platform administrators leave this empty.
            </p>
          </div>
        )}

        <div className="space-y-1.5">
          <Label htmlFor="login-email">Email</Label>
          <Input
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
            aria-invalid={emailError ? 'true' : 'false'}
            aria-describedby={emailError ? 'login-email-error' : undefined}
            className="text-base"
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
            <p
              id="login-email-error"
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {emailError}
            </p>
          )}
        </div>

        <div className="space-y-1.5">
          <Label htmlFor="login-password">Password</Label>
          <div className="relative">
            <Input
              ref={passwordRef}
              id="login-password"
              name="password"
              type={showPassword ? 'text' : 'password'}
              autoComplete="current-password"
              enterKeyHint="done"
              required
              aria-invalid={passwordError ? 'true' : 'false'}
              aria-describedby={passwordError ? 'login-password-error' : undefined}
              className="pr-11 text-base"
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
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={showPassword ? 'Hide password' : 'Show password'}
              aria-pressed={showPassword}
              aria-controls="login-password"
              onClick={() => setShowPassword((prev) => !prev)}
              className="absolute inset-y-0 end-0 h-[var(--control-height)] w-[var(--control-height)] text-muted-foreground hover:bg-transparent hover:text-foreground"
            >
              {showPassword ? (
                <EyeOff className="size-4" aria-hidden="true" focusable="false" />
              ) : (
                <Eye className="size-4" aria-hidden="true" focusable="false" />
              )}
            </Button>
          </div>
          {passwordError && (
            <p
              id="login-password-error"
              className="text-xs font-medium text-[var(--color-critical-fg)]"
            >
              {passwordError}
            </p>
          )}
        </div>

        <Button type="submit" className="w-full" disabled={isSubmitting}>
          {isSubmitting ? 'Signing in...' : 'Sign In'}
        </Button>
      </form>

      {loginOptions?.signup && (
        <p className="text-center text-sm text-muted-foreground">
          New to kinet?{' '}
          <AuthLink to="/signup">Create an account</AuthLink>
        </p>
      )}
    </AuthCard>
  );
}
