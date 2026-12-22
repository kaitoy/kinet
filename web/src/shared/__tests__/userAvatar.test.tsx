import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { UserAvatar } from '../UserAvatar';

describe('UserAvatar', () => {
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
});
