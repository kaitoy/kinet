import { act, cleanup, render, waitFor } from '@testing-library/react';
import { createRef } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CaptchaWidget, type CaptchaWidgetHandle } from '../CaptchaWidget';

type CallbackMap = {
  callback?: (token: string) => void;
  'expired-callback'?: () => void;
  'error-callback'?: () => void;
};

describe('CaptchaWidget', () => {
  const win = window as unknown as Record<string, unknown>;

  beforeEach(() => {
    document.head.innerHTML = '';
    delete win.turnstile;
    delete win.hcaptcha;
    delete win.grecaptcha;
  });

  afterEach(() => {
    cleanup();
    document.head.innerHTML = '';
    delete win.turnstile;
    delete win.hcaptcha;
    delete win.grecaptcha;
  });

  it('renders Turnstile, reports solve/expire/error, resets, and removes on unmount', async () => {
    let capturedCallbacks: CallbackMap = {};
    const renderMock = vi.fn((_el: HTMLElement, opts: CallbackMap & { sitekey: string }) => {
      capturedCallbacks = opts;
      return 'ts-widget-1';
    });
    const resetMock = vi.fn();
    const removeMock = vi.fn();
    win.turnstile = { render: renderMock, reset: resetMock, remove: removeMock };

    const onTokenChange = vi.fn();
    const onError = vi.fn();
    const ref = createRef<CaptchaWidgetHandle>();

    const { unmount } = render(
      <CaptchaWidget
        ref={ref}
        config={{ provider: 'turnstile', site_key: 'ts-site-key' }}
        onTokenChange={onTokenChange}
        onError={onError}
      />,
    );

    await waitFor(() => expect(renderMock).toHaveBeenCalledTimes(1));
    expect(renderMock.mock.calls[0][1]).toMatchObject({ sitekey: 'ts-site-key' });

    act(() => capturedCallbacks.callback?.('ts-token-123'));
    expect(onTokenChange).toHaveBeenLastCalledWith('ts-token-123');

    act(() => capturedCallbacks['expired-callback']?.());
    expect(onTokenChange).toHaveBeenLastCalledWith(null);

    act(() => capturedCallbacks['error-callback']?.());
    expect(onTokenChange).toHaveBeenLastCalledWith(null);
    expect(onError).toHaveBeenCalled();

    act(() => ref.current?.reset());
    expect(resetMock).toHaveBeenCalledWith('ts-widget-1');

    unmount();
    expect(removeMock).toHaveBeenCalledWith('ts-widget-1');
  });

  it('renders hCaptcha, handles solve/reset, and removes on unmount', async () => {
    let capturedCallbacks: CallbackMap = {};
    const renderMock = vi.fn((_el: HTMLElement, opts: CallbackMap & { sitekey: string }) => {
      capturedCallbacks = opts;
      return 'hc-widget-1';
    });
    const resetMock = vi.fn();
    const removeMock = vi.fn();
    win.hcaptcha = { render: renderMock, reset: resetMock, remove: removeMock };

    const onTokenChange = vi.fn();
    const ref = createRef<CaptchaWidgetHandle>();

    const { unmount } = render(
      <CaptchaWidget
        ref={ref}
        config={{ provider: 'hcaptcha', site_key: 'hc-site-key' }}
        onTokenChange={onTokenChange}
      />,
    );

    await waitFor(() => expect(renderMock).toHaveBeenCalledTimes(1));
    expect(renderMock.mock.calls[0][1]).toMatchObject({ sitekey: 'hc-site-key' });

    act(() => capturedCallbacks.callback?.('hc-token-123'));
    expect(onTokenChange).toHaveBeenLastCalledWith('hc-token-123');

    act(() => ref.current?.reset());
    expect(resetMock).toHaveBeenCalledWith('hc-widget-1');

    unmount();
    expect(removeMock).toHaveBeenCalledWith('hc-widget-1');
  });

  it('renders reCAPTCHA Enterprise checkbox via ready() and resets cleanly', async () => {
    let capturedCallbacks: CallbackMap = {};
    const renderMock = vi.fn((_el: HTMLElement, opts: CallbackMap & { sitekey: string }) => {
      capturedCallbacks = opts;
      return 42;
    });
    const resetMock = vi.fn();
    win.grecaptcha = {
      enterprise: {
        ready: (cb: () => void) => cb(),
        render: renderMock,
        reset: resetMock,
        execute: vi.fn(),
      },
    };

    const onTokenChange = vi.fn();
    const ref = createRef<CaptchaWidgetHandle>();

    render(
      <CaptchaWidget
        ref={ref}
        config={{
          provider: 'recaptcha_enterprise',
          site_key: 'rc-checkbox-key',
          recaptcha_mode: 'checkbox',
        }}
        onTokenChange={onTokenChange}
      />,
    );

    await waitFor(() => expect(renderMock).toHaveBeenCalledTimes(1));
    expect(renderMock.mock.calls[0][1]).toMatchObject({ sitekey: 'rc-checkbox-key' });

    act(() => capturedCallbacks.callback?.('rc-checkbox-tok'));
    expect(onTokenChange).toHaveBeenLastCalledWith('rc-checkbox-tok');

    act(() => ref.current?.reset());
    expect(resetMock).toHaveBeenCalledWith(42);
  });

  it('executes invisible reCAPTCHA Enterprise score mode with signup action', async () => {
    const executeMock = vi.fn(async () => 'rc-score-tok');
    win.grecaptcha = {
      enterprise: {
        ready: (cb: () => void) => cb(),
        render: vi.fn(),
        reset: vi.fn(),
        execute: executeMock,
      },
    };

    const ref = createRef<CaptchaWidgetHandle>();
    render(
      <CaptchaWidget
        ref={ref}
        config={{
          provider: 'recaptcha_enterprise',
          site_key: 'rc-score-key',
          recaptcha_mode: 'score',
        }}
        onTokenChange={vi.fn()}
      />,
    );

    const token = await ref.current?.execute();
    expect(token).toBe('rc-score-tok');
    expect(executeMock).toHaveBeenCalledWith('rc-score-key', { action: 'signup' });
  });

  it('reports script load errors via onError', async () => {
    const onError = vi.fn();
    render(
      <CaptchaWidget
        config={{ provider: 'turnstile', site_key: 'ts-site-key' }}
        onTokenChange={vi.fn()}
        onError={onError}
      />,
    );

    const script = document.head.querySelector('script');
    expect(script).toBeTruthy();
    act(() => {
      script?.dispatchEvent(new Event('error'));
    });

    await waitFor(() => expect(onError).toHaveBeenCalledTimes(1));
  });

  it('catches synchronous throws inside async grecaptcha.enterprise.ready for both execute and render', async () => {
    win.grecaptcha = {
      enterprise: {
        ready: (cb: () => void) => {
          setTimeout(cb, 0);
        },
        render: () => {
          throw new Error('sync render boom');
        },
        reset: vi.fn(),
        execute: () => {
          throw new Error('sync execute boom');
        },
      },
    };

    const onRenderError = vi.fn();
    render(
      <CaptchaWidget
        config={{
          provider: 'recaptcha_enterprise',
          site_key: 'rc-key',
          recaptcha_mode: 'checkbox',
        }}
        onTokenChange={vi.fn()}
        onError={onRenderError}
      />,
    );
    await waitFor(() => expect(onRenderError).toHaveBeenCalledTimes(1));

    const scoreRef = createRef<CaptchaWidgetHandle>();
    render(
      <CaptchaWidget
        ref={scoreRef}
        config={{
          provider: 'recaptcha_enterprise',
          site_key: 'rc-key',
          recaptcha_mode: 'score',
        }}
        onTokenChange={vi.fn()}
      />,
    );
    await expect(scoreRef.current?.execute()).rejects.toThrow(/sync execute boom/);
  });

  it('re-renders on live data-theme changes and ignores new config object identities with identical values', async () => {
    document.documentElement.dataset.theme = 'light';
    const renderMock = vi
      .fn()
      .mockReturnValueOnce('ts-light-1')
      .mockReturnValueOnce('ts-dark-2');
    const removeMock = vi.fn();
    win.turnstile = { render: renderMock, reset: vi.fn(), remove: removeMock };

    const onTokenChange = vi.fn();
    const { rerender } = render(
      <CaptchaWidget
        config={{ provider: 'turnstile', site_key: 'ts-site-key' }}
        onTokenChange={onTokenChange}
      />,
    );

    await waitFor(() => expect(renderMock).toHaveBeenCalledTimes(1));
    expect(renderMock.mock.calls[0][1]).toMatchObject({ theme: 'light' });

    // Re-rendering with a fresh object literal having the same primitive values must NOT tear down the widget.
    rerender(
      <CaptchaWidget
        config={{ provider: 'turnstile', site_key: 'ts-site-key' }}
        onTokenChange={onTokenChange}
      />,
    );
    expect(renderMock).toHaveBeenCalledTimes(1);
    expect(removeMock).not.toHaveBeenCalled();

    // Toggling data-theme to dark re-renders the widget in dark theme and cleans up the old one.
    act(() => {
      document.documentElement.dataset.theme = 'dark';
    });
    await waitFor(() => expect(renderMock).toHaveBeenCalledTimes(2));
    expect(removeMock).toHaveBeenCalledWith('ts-light-1');
    expect(renderMock.mock.calls[1][1]).toMatchObject({ theme: 'dark' });
  });
});
