// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import { colorScheme } from '#lib/features/preferences/scheme.ts';

// Persistence through Tauri (tauri-plugin-store) and the native window are followed
// lazily, and do nothing outside the runtime; what can be unit-tested is the document
// attribute and the localStorage mirror that the no-FOUC boot reads.
describe('theme store', () => {
  beforeEach(() => {
    localStorage.clear();
    colorScheme.set('dark');
  });

  it('sets data-theme and mirrors to localStorage', () => {
    colorScheme.set('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(localStorage.getItem('vtx-theme')).toBe('light');
    expect(get(colorScheme)).toBe('light');
  });

  it('toggle flips dark↔light and re-persists each time', () => {
    colorScheme.toggle();
    expect(get(colorScheme)).toBe('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(localStorage.getItem('vtx-theme')).toBe('light');

    colorScheme.toggle();
    expect(get(colorScheme)).toBe('dark');
    expect(document.documentElement.getAttribute('data-theme')).toBe('dark');
    expect(localStorage.getItem('vtx-theme')).toBe('dark');
  });
});
