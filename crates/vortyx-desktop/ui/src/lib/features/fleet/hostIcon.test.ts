import { describe, expect, it } from 'vitest';
import { fitWithin, isSupportedImage } from '#lib/features/fleet/hostIcon.ts';

describe('isSupportedImage', () => {
  it('accepts PNG and JPEG by type', () => {
    expect(isSupportedImage({ name: 'a', type: 'image/png' })).toBe(true);
    expect(isSupportedImage({ name: 'a', type: 'image/jpeg' })).toBe(true);
  });

  it('falls back to the extension when the type is empty', () => {
    expect(isSupportedImage({ name: 'logo.JPG', type: '' })).toBe(true);
    expect(isSupportedImage({ name: 'logo.jpeg', type: '' })).toBe(true);
    expect(isSupportedImage({ name: 'logo.png', type: '' })).toBe(true);
  });

  it('refuses anything else', () => {
    expect(isSupportedImage({ name: 'logo.svg', type: 'image/svg+xml' })).toBe(false);
    expect(isSupportedImage({ name: 'logo.gif', type: 'image/gif' })).toBe(false);
    expect(isSupportedImage({ name: 'logo.png', type: 'text/html' })).toBe(false);
    expect(isSupportedImage({ name: 'notes.txt', type: '' })).toBe(false);
  });
});

describe('fitWithin', () => {
  it('scales a wide picture down by its width, keeping the proportions', () => {
    expect(fitWithin(1600, 350, 128)).toEqual({ width: 128, height: 28 });
  });

  it('scales a tall picture down by its height', () => {
    expect(fitWithin(350, 1600, 128)).toEqual({ width: 28, height: 128 });
  });

  it('never enlarges a small picture', () => {
    expect(fitWithin(40, 20, 128)).toEqual({ width: 40, height: 20 });
  });

  it('never collapses a side to nothing', () => {
    expect(fitWithin(10000, 1, 128)).toEqual({ width: 128, height: 1 });
  });
});
