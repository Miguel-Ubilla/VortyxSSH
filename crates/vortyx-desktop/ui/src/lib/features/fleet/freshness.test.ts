import { describe, expect, it } from 'vitest';
import { relativeAge } from '#lib/features/fleet/freshness.ts';

const NOW = 1_800_000_000_000;

describe('relativeAge', () => {
  it('reads "now" for a fresh check', () => {
    expect(relativeAge(NOW - 4_000, NOW, 'en')).toBe('now');
  });

  it('counts minutes and hours', () => {
    expect(relativeAge(NOW - 11 * 60_000, NOW, 'en')).toBe('11 min. ago');
    expect(relativeAge(NOW - 2 * 3_600_000, NOW, 'en')).toBe('2 hr. ago');
  });

  it('follows the language', () => {
    expect(relativeAge(NOW - 11 * 60_000, NOW, 'es')).toMatch(/hace 11 min/);
  });

  it('never goes negative when the clock lags the sample', () => {
    expect(relativeAge(NOW + 9_000, NOW, 'en')).toBe('now');
  });
});
