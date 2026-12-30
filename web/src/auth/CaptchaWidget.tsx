import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from 'react';
import type { PublicCaptchaConfig } from '@/shared/types';

/** Imperative controls exposed by {@link CaptchaWidget}. */
export interface CaptchaWidgetHandle {
  /** Reset a visible CAPTCHA widget so the visitor can solve a fresh single-use challenge. */
  reset: () => void;
  /** Obtain a fresh token on demand (used by invisible score-based reCAPTCHA Enterprise). */
  execute: () => Promise<string>;
}

/** Props accepted by {@link CaptchaWidget}. */
export interface CaptchaWidgetProps {
  /** Active public CAPTCHA provider configuration from `GET /api/v1/auth/login-options`. */
  config: PublicCaptchaConfig;
  /** Invoked whenever a visible widget produces, expires, or clears a token. */
  onTokenChange: (token: string | null) => void;
  /** Optional callback invoked when the provider script or widget fails to load or run. */
  onError?: (message: string) => void;
}

interface TurnstileApi {
  render: (
    container: HTMLElement,
    options: {
      sitekey: string;
      theme?: 'light' | 'dark' | 'auto';
      callback?: (token: string) => void;
      'expired-callback'?: () => void;
      'error-callback'?: () => void;
    },
  ) => string;
  reset: (widgetId?: string) => void;
  remove: (widgetId?: string) => void;
}

interface HcaptchaApi {
  render: (
    container: HTMLElement,
    options: {
      sitekey: string;
      theme?: 'light' | 'dark';
      callback?: (token: string) => void;
      'expired-callback'?: () => void;
      'error-callback'?: () => void;
    },
  ) => string;
  reset: (widgetId?: string) => void;
  remove?: (widgetId?: string) => void;
}

interface RecaptchaEnterpriseApi {
  ready: (callback: () => void) => void;
  render: (
    container: HTMLElement,
    options: {
      sitekey: string;
      theme?: 'light' | 'dark';
      callback?: (token: string) => void;
      'expired-callback'?: () => void;
      'error-callback'?: () => void;
    },
  ) => number;
  reset: (widgetId?: number) => void;
  execute: (siteKey: string, options: { action: string }) => Promise<string>;
}

interface CaptchaWindow extends Window {
  turnstile?: TurnstileApi;
  hcaptcha?: HcaptchaApi;
  grecaptcha?: {
    enterprise?: RecaptchaEnterpriseApi;
  };
}

const TURNSTILE_SCRIPT_URL = 'https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit';
const HCAPTCHA_SCRIPT_URL = 'https://js.hcaptcha.com/1/api.js?render=explicit';
const RECAPTCHA_CHECKBOX_SCRIPT_URL =
  'https://www.google.com/recaptcha/enterprise.js?render=explicit';
const SIGNUP_ACTION = 'signup';

const pendingScriptLoads = new Map<string, Promise<void>>();

/**
 * Return `true` when the given CAPTCHA config uses an invisible score-based flow that executes on
 * form submission rather than rendering a visible challenge widget.
 */
export function isInvisibleCaptcha(config: PublicCaptchaConfig): boolean {
  return config.provider === 'recaptcha_enterprise' && config.recaptcha_mode === 'score';
}

function getWidgetTheme(): 'light' | 'dark' {
  return document.documentElement.dataset.theme === 'dark' ? 'dark' : 'light';
}

function isProviderGlobalReady(config: PublicCaptchaConfig): boolean {
  const win = window as CaptchaWindow;
  switch (config.provider) {
    case 'turnstile':
      return typeof win.turnstile?.render === 'function';
    case 'hcaptcha':
      return typeof win.hcaptcha?.render === 'function';
    case 'recaptcha_enterprise':
      return typeof win.grecaptcha?.enterprise?.ready === 'function';
  }
}

function scriptUrlFor(config: PublicCaptchaConfig): string {
  switch (config.provider) {
    case 'turnstile':
      return TURNSTILE_SCRIPT_URL;
    case 'hcaptcha':
      return HCAPTCHA_SCRIPT_URL;
    case 'recaptcha_enterprise':
      if (config.recaptcha_mode === 'score') {
        return `https://www.google.com/recaptcha/enterprise.js?render=${encodeURIComponent(config.site_key)}`;
      }
      return RECAPTCHA_CHECKBOX_SCRIPT_URL;
  }
}

function loadScript(src: string): Promise<void> {
  const existing = Array.from(document.querySelectorAll('script')).find(
    (el) => el.getAttribute('src') === src,
  );
  if (existing && existing.dataset.loaded === 'true') {
    return Promise.resolve();
  }

  const inflight = pendingScriptLoads.get(src);
  if (inflight) {
    return inflight;
  }

  const promise = new Promise<void>((resolve, reject) => {
    const script = existing ?? document.createElement('script');
    if (!existing) {
      script.src = src;
      script.async = true;
      script.defer = true;
    }

    const handleLoad = () => {
      script.dataset.loaded = 'true';
      pendingScriptLoads.delete(src);
      resolve();
    };
    const handleError = () => {
      pendingScriptLoads.delete(src);
      script.remove();
      reject(new Error('Failed to load CAPTCHA verification script.'));
    };

    script.addEventListener('load', handleLoad, { once: true });
    script.addEventListener('error', handleError, { once: true });

    if (!existing) {
      document.head.appendChild(script);
    }
  });

  pendingScriptLoads.set(src, promise);
  return promise;
}

async function ensureProviderReady(config: PublicCaptchaConfig): Promise<void> {
  if (isProviderGlobalReady(config)) {
    return;
  }
  await loadScript(scriptUrlFor(config));
  if (!isProviderGlobalReady(config)) {
    throw new Error('CAPTCHA verification widget did not initialize.');
  }
}

/**
 * Reusable zero-dependency CAPTCHA widget supporting Cloudflare Turnstile, hCaptcha, and Google
 * Cloud reCAPTCHA Enterprise (`checkbox` and invisible `score` modes).
 */
export const CaptchaWidget = forwardRef<CaptchaWidgetHandle, CaptchaWidgetProps>(
  function CaptchaWidget({ config, onTokenChange, onError }, ref) {
    const containerRef = useRef<HTMLDivElement | null>(null);
    const widgetIdRef = useRef<string | number | null>(null);
    const onTokenChangeRef = useRef(onTokenChange);
    const onErrorRef = useRef(onError);
    const [theme, setTheme] = useState<'light' | 'dark'>(getWidgetTheme);

    onTokenChangeRef.current = onTokenChange;
    onErrorRef.current = onError;

    const { provider, site_key: siteKey, recaptcha_mode: recaptchaMode } = config;
    const invisible = isInvisibleCaptcha(config);

    useEffect(() => {
      if (typeof MutationObserver === 'undefined') {
        return;
      }
      const root = document.documentElement;
      const observer = new MutationObserver(() => {
        setTheme(getWidgetTheme());
      });
      observer.observe(root, { attributes: true, attributeFilter: ['data-theme'] });
      return () => observer.disconnect();
    }, []);

    useImperativeHandle(
      ref,
      () => ({
        reset() {
          const win = window as CaptchaWindow;
          const widgetId = widgetIdRef.current;
          onTokenChangeRef.current(null);
          if (widgetId === null) {
            return;
          }
          if (provider === 'turnstile' && typeof widgetId === 'string') {
            win.turnstile?.reset(widgetId);
          } else if (provider === 'hcaptcha' && typeof widgetId === 'string') {
            win.hcaptcha?.reset(widgetId);
          } else if (
            provider === 'recaptcha_enterprise' &&
            recaptchaMode !== 'score' &&
            typeof widgetId === 'number'
          ) {
            win.grecaptcha?.enterprise?.reset(widgetId);
          }
        },
        async execute() {
          const currentConfig: PublicCaptchaConfig = {
            provider,
            site_key: siteKey,
            recaptcha_mode: recaptchaMode,
          };
          if (!isInvisibleCaptcha(currentConfig)) {
            throw new Error('execute() is only supported for invisible score-based CAPTCHA.');
          }
          await ensureProviderReady(currentConfig);
          const enterprise = (window as CaptchaWindow).grecaptcha?.enterprise;
          if (!enterprise) {
            throw new Error('reCAPTCHA Enterprise failed to initialize.');
          }
          return new Promise<string>((resolve, reject) => {
            try {
              enterprise.ready(() => {
                try {
                  Promise.resolve(enterprise.execute(siteKey, { action: SIGNUP_ACTION }))
                    .then((token) => {
                      if (!token) {
                        reject(new Error('CAPTCHA verification returned an empty token.'));
                        return;
                      }
                      resolve(token);
                    })
                    .catch((err) => {
                      reject(
                        err instanceof Error
                          ? err
                          : new Error('CAPTCHA verification failed. Please try again.'),
                      );
                    });
                } catch (err) {
                  reject(
                    err instanceof Error
                      ? err
                      : new Error('CAPTCHA verification failed. Please try again.'),
                  );
                }
              });
            } catch (err) {
              reject(
                err instanceof Error
                  ? err
                  : new Error('CAPTCHA verification failed. Please try again.'),
              );
            }
          });
        },
      }),
      [provider, siteKey, recaptchaMode],
    );

    useEffect(() => {
      const currentConfig: PublicCaptchaConfig = {
        provider,
        site_key: siteKey,
        recaptcha_mode: recaptchaMode,
      };
      let cancelled = false;
      widgetIdRef.current = null;
      onTokenChangeRef.current(null);

      if (invisible) {
        void ensureProviderReady(currentConfig).catch((err) => {
          if (!cancelled) {
            onErrorRef.current?.(
              err instanceof Error
                ? err.message
                : 'Unable to load CAPTCHA verification. Please try again.',
            );
          }
        });
        return () => {
          cancelled = true;
        };
      }

      const container = containerRef.current;
      if (!container) {
        return;
      }
      container.innerHTML = '';

      void ensureProviderReady(currentConfig)
        .then(() => {
          if (cancelled || !containerRef.current) {
            return;
          }
          const win = window as CaptchaWindow;
          const callbacks = {
            sitekey: siteKey,
            theme,
            callback: (token: string) => {
              if (!cancelled) {
                onTokenChangeRef.current(token || null);
              }
            },
            'expired-callback': () => {
              if (!cancelled) {
                onTokenChangeRef.current(null);
              }
            },
            'error-callback': () => {
              if (!cancelled) {
                onTokenChangeRef.current(null);
                onErrorRef.current?.(
                  'CAPTCHA verification encountered an error. Please try again.',
                );
              }
            },
          };

          if (provider === 'turnstile' && win.turnstile) {
            widgetIdRef.current = win.turnstile.render(containerRef.current, callbacks);
          } else if (provider === 'hcaptcha' && win.hcaptcha) {
            widgetIdRef.current = win.hcaptcha.render(containerRef.current, callbacks);
          } else if (provider === 'recaptcha_enterprise' && win.grecaptcha?.enterprise) {
            const enterprise = win.grecaptcha.enterprise;
            enterprise.ready(() => {
              if (cancelled || !containerRef.current) {
                return;
              }
              try {
                widgetIdRef.current = enterprise.render(containerRef.current, callbacks);
              } catch (err) {
                if (!cancelled) {
                  onTokenChangeRef.current(null);
                  onErrorRef.current?.(
                    err instanceof Error
                      ? err.message
                      : 'Unable to render CAPTCHA verification. Please try again.',
                  );
                }
              }
            });
          }
        })
        .catch((err) => {
          if (!cancelled) {
            onTokenChangeRef.current(null);
            onErrorRef.current?.(
              err instanceof Error
                ? err.message
                : 'Unable to load CAPTCHA verification. Please try again.',
            );
          }
        });

      return () => {
        cancelled = true;
        const win = window as CaptchaWindow;
        const widgetId = widgetIdRef.current;
        widgetIdRef.current = null;
        if (widgetId !== null) {
          if (provider === 'turnstile' && typeof widgetId === 'string') {
            win.turnstile?.remove(widgetId);
          } else if (provider === 'hcaptcha' && typeof widgetId === 'string') {
            win.hcaptcha?.remove?.(widgetId);
          }
        }
        if (containerRef.current) {
          containerRef.current.innerHTML = '';
        }
      };
    }, [provider, siteKey, recaptchaMode, invisible, theme]);

    if (invisible) {
      return null;
    }

    return (
      <div
        ref={containerRef}
        className="flex min-h-[65px] items-center justify-center"
        data-captcha-provider={config.provider}
      />
    );
  },
);
