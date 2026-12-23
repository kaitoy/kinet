import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearAuthSession, setAccessToken } from '@/shared/api';
import { clearAvatarCache } from '@/shared/avatarCache';
import { UserAvatar } from '../UserAvatar';

describe('UserAvatar', () => {
  const originalFetch = globalThis.fetch;
  const originalCreateObjectURL = URL.createObjectURL;
  const originalRevokeObjectURL = URL.revokeObjectURL;

  beforeEach(() => {
    clearAuthSession();
    clearAvatarCache();
    URL.createObjectURL = vi.fn(() => 'blob:avatar-img');
    URL.revokeObjectURL = vi.fn();
  });

  afterEach(() => {
    cleanup();
    clearAuthSession();
    clearAvatarCache();
    globalThis.fetch = originalFetch;
    URL.createObjectURL = originalCreateObjectURL;
    URL.revokeObjectURL = originalRevokeObjectURL;
    vi.restoreAllMocks();
  });

  it('renders decorative emblem avatar by default with zero clipPath elements and CSS token variables', () => {
    const { container } = render(<UserAvatar seed="user-0195" />);
    const svg = container.querySelector('svg');
    expect(svg).not.toBeNull();
    expect(svg?.getAttribute('data-avatar-variant')).toBe('emblem');
    expect(svg?.getAttribute('aria-hidden')).toBe('true');
    expect(svg?.getAttribute('focusable')).toBe('false');
    expect(svg?.getAttribute('width')).toBe('24');
    expect(svg?.getAttribute('height')).toBe('24');
    expect(container.querySelectorAll('clipPath')).toHaveLength(0);
    expect(container.querySelectorAll('defs')).toHaveLength(0);
    expect(svg?.innerHTML).toContain('var(--avatar-');
    expect(container.querySelector('.kinet-avatar-frame')).not.toBeNull();
  });

  it('renders critter variant with <= 3 path elements and preserves the exact same palette index as emblem', () => {
    const { container: emblemContainer } = render(
      <UserAvatar seed="0195b2c0-77a1-7000-8111" variant="emblem" />,
    );
    const { container: critterContainer } = render(
      <UserAvatar seed="0195b2c0-77a1-7000-8111" variant="critter" size={18} />,
    );

    const emblemSvg = emblemContainer.querySelector('svg')!;
    const critterSvg = critterContainer.querySelector('svg')!;

    expect(critterSvg.getAttribute('data-avatar-variant')).toBe('critter');
    expect(critterSvg.getAttribute('width')).toBe('18');
    expect(critterSvg.getAttribute('height')).toBe('18');
    expect(critterSvg.getAttribute('data-avatar-palette')).toBe(
      emblemSvg.getAttribute('data-avatar-palette'),
    );
    expect(critterSvg.querySelectorAll('path').length).toBeGreaterThanOrEqual(2);
    expect(critterSvg.querySelectorAll('path').length).toBeLessThanOrEqual(3);
  });

  it('exposes role="img" and aria-label without aria-hidden when standalone label is provided', () => {
    render(<UserAvatar seed="user-0195" label="Aoi Sato" />);
    const img = screen.getByRole('img', { name: 'Aoi Sato' });
    expect(img.getAttribute('aria-hidden')).toBeNull();
  });

  it('loads and caches authenticated custom avatar images when avatarUpdatedAt is provided and falls back on error', async () => {
    setAccessToken('tok-avatar');
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString();
      if (url === '/api/v1/users/user-custom-1/avatar') {
        return new Response(new Uint8Array([0x89, 0x50, 0x4e, 0x47]), {
          status: 200,
          headers: { 'Content-Type': 'image/png' },
        });
      }
      return new Response('Not found', { status: 404 });
    });
    globalThis.fetch = fetchMock as typeof fetch;

    const { container } = render(
      <UserAvatar
        seed="user-custom-1"
        userId="user-custom-1"
        avatarUpdatedAt="2026-12-23T12:00:00Z"
        size={36}
        shape="circle"
      />,
    );

    await waitFor(() => {
      const img = container.querySelector('img[data-avatar-variant="custom"]');
      expect(img).not.toBeNull();
      expect(img?.getAttribute('src')).toBe('blob:avatar-img');
      expect(img?.getAttribute('alt')).toBe('');
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Fallback when custom fetch returns 404
    const { container: fallbackContainer } = render(
      <UserAvatar
        seed="user-missing"
        userId="user-missing"
        avatarUpdatedAt="2026-12-23T12:00:00Z"
        variant="critter"
      />,
    );
    await waitFor(() => {
      expect(fetchMock).toHaveBeenCalledTimes(2);
    });
    expect(fallbackContainer.querySelector('svg[data-avatar-variant="critter"]')).not.toBeNull();

    // Clearing auth session revokes cached object URLs
    clearAuthSession();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:avatar-img');
  });
});
