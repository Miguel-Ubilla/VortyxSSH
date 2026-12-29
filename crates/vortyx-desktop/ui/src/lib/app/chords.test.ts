// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { isTabCloseChord, isGroupKey, isSearchChord, isReloadKey, isPrivacyChord } from '#lib/app/chords.ts';
import { modalFlags } from '#lib/app/modalFlags.ts';
import { commandSearch } from '#lib/app/commandSearch.ts';

describe('palette chord (⌘K / Ctrl+K)', () => {
  const chord = (init: KeyboardEventInit) => isSearchChord(new KeyboardEvent('keydown', init));

  it('matches ⌘K and Ctrl+K (either modifier, either case)', () => {
    expect(chord({ key: 'k', metaKey: true })).toBe(true);
    expect(chord({ key: 'k', ctrlKey: true })).toBe(true);
    expect(chord({ key: 'K', metaKey: true })).toBe(true);
  });

  it('rejects auto-repeat, Alt-composed, IME-composing, unmodified, and other keys', () => {
    expect(chord({ key: 'k', metaKey: true, repeat: true })).toBe(false);
    expect(chord({ key: 'k', metaKey: true, altKey: true })).toBe(false);
    expect(chord({ key: 'k', metaKey: true, isComposing: true })).toBe(false);
    expect(chord({ key: 'k' })).toBe(false);
    expect(chord({ key: 'b', metaKey: true })).toBe(false);
  });

  it('fires even while typing in an input', () => {
    const input = document.createElement('input');
    document.body.append(input);
    let matched = false;
    input.addEventListener('keydown', (e) => (matched = isSearchChord(e)));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }));
    input.remove();
    expect(matched).toBe(true);
  });
});

describe('close-tab chord (⌘W)', () => {
  const chord = (init: KeyboardEventInit) => isTabCloseChord(new KeyboardEvent('keydown', init));

  it('matches ⌘W, by key or by physical key', () => {
    expect(chord({ key: 'w', metaKey: true })).toBe(true);
    expect(chord({ key: 'W', metaKey: true })).toBe(true);
    // On AZERTY, W sits where QWERTY has Z.
    expect(chord({ key: 'w', code: 'KeyZ', metaKey: true })).toBe(true);
    // In a Greek layout the key is called ς.
    expect(chord({ key: '\u03c2', code: 'KeyW', metaKey: true })).toBe(true);
  });

  it('leaves the W key to a Latin layout that puts another character there', () => {
    expect(chord({ key: 'z', code: 'KeyW', metaKey: true })).toBe(false); // ⌘Z on AZERTY
    expect(chord({ key: ',', code: 'KeyW', metaKey: true })).toBe(false); // ⌘, on Dvorak
  });

  it('leaves Ctrl+W to the shell, ⌘⇧W to the window, and a held chord at one tab', () => {
    expect(chord({ key: 'w', ctrlKey: true })).toBe(false);
    expect(chord({ key: 'w', metaKey: true, shiftKey: true })).toBe(false);
    expect(chord({ key: 'w', metaKey: true, altKey: true })).toBe(false);
    expect(chord({ key: 'w', metaKey: true, repeat: true })).toBe(false);
    expect(chord({ key: 'w' })).toBe(false);
  });
});

describe('streamer chord (⌘⇧S / Ctrl+Shift+S)', () => {
  const chord = (init: KeyboardEventInit) => isPrivacyChord(new KeyboardEvent('keydown', init));

  it('matches ⌘⇧S and Ctrl+Shift+S, either case', () => {
    expect(chord({ key: 'S', code: 'KeyS', metaKey: true, shiftKey: true })).toBe(true);
    expect(chord({ key: 's', code: 'KeyS', ctrlKey: true, shiftKey: true })).toBe(true);
  });

  it('goes by the physical key under a non-Latin layout, but not for another Latin letter', () => {
    expect(chord({ key: 'Σ', code: 'KeyS', ctrlKey: true, shiftKey: true })).toBe(true);
    expect(chord({ key: 'Unidentified', code: 'KeyS', ctrlKey: true, shiftKey: true })).toBe(true);
    expect(chord({ key: 'O', code: 'KeyS', ctrlKey: true, shiftKey: true })).toBe(false); // on Dvorak
  });

  it('rejects auto-repeat, Alt, IME composing, a missing Shift or modifier, and other keys', () => {
    expect(chord({ key: 'S', metaKey: true, shiftKey: true, repeat: true })).toBe(false);
    expect(chord({ key: 'S', metaKey: true, shiftKey: true, altKey: true })).toBe(false);
    expect(chord({ key: 'S', metaKey: true, shiftKey: true, isComposing: true })).toBe(false);
    expect(chord({ key: 's', metaKey: true })).toBe(false);
    expect(chord({ key: 'S', shiftKey: true })).toBe(false);
    expect(chord({ key: 'K', metaKey: true, shiftKey: true })).toBe(false);
  });

  it('fires even while typing in an input', () => {
    const input = document.createElement('input');
    document.body.append(input);
    let matched = false;
    input.addEventListener('keydown', (e) => (matched = isPrivacyChord(e)));
    input.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'S', ctrlKey: true, shiftKey: true, bubbles: true })
    );
    input.remove();
    expect(matched).toBe(true);
  });
});

describe('refresh hotkey (r)', () => {
  const hot = (init: KeyboardEventInit) => isReloadKey(new KeyboardEvent('keydown', init));

  it('matches a bare r/R with no modifier', () => {
    expect(hot({ key: 'r' })).toBe(true);
    expect(hot({ key: 'R' })).toBe(true);
  });

  it('rejects any modifier, auto-repeat, IME composing, and other keys', () => {
    expect(hot({ key: 'r', metaKey: true })).toBe(false);
    expect(hot({ key: 'r', ctrlKey: true })).toBe(false);
    expect(hot({ key: 'r', altKey: true })).toBe(false);
    expect(hot({ key: 'r', repeat: true })).toBe(false);
    expect(hot({ key: 'r', isComposing: true })).toBe(false);
    expect(hot({ key: 's' })).toBe(false);
  });

  it('does not fire while typing in an editable field (never eats a keystroke)', () => {
    const input = document.createElement('input');
    document.body.append(input);
    let matched = true;
    input.addEventListener('keydown', (e) => (matched = isReloadKey(e)));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'r', bubbles: true }));
    input.remove();
    expect(matched).toBe(false);
  });
});

describe('group hotkey (g)', () => {
  const hot = (init: KeyboardEventInit) => isGroupKey(new KeyboardEvent('keydown', init));

  it('matches a bare g/G and rejects modifiers, repeat and other keys', () => {
    expect(hot({ key: 'g' })).toBe(true);
    expect(hot({ key: 'G' })).toBe(true);
    expect(hot({ key: 'g', ctrlKey: true })).toBe(false);
    expect(hot({ key: 'g', repeat: true })).toBe(false);
    expect(hot({ key: 'r' })).toBe(false);
  });

  it('ignores a keydown without a key, as autofill sends', () => {
    expect(isGroupKey(new Event('keydown') as KeyboardEvent)).toBe(false);
  });

  it('does not fire while typing in an editable field', () => {
    const input = document.createElement('input');
    document.body.append(input);
    let matched = true;
    input.addEventListener('keydown', (e) => (matched = isGroupKey(e)));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }));
    input.remove();
    expect(matched).toBe(false);
  });
});

describe('dashboard hotkeys under a modal', () => {
  it('ignore r and g while any dialog is open', () => {
    const id = Symbol('dialog');
    modalFlags.set([id]);
    try {
      expect(isReloadKey(new KeyboardEvent('keydown', { key: 'r' }))).toBe(false);
      expect(isGroupKey(new KeyboardEvent('keydown', { key: 'g' }))).toBe(false);
    } finally {
      modalFlags.set([]);
    }
    expect(isGroupKey(new KeyboardEvent('keydown', { key: 'g' }))).toBe(true);
  });

  it('ignore r and g while the command palette is open', () => {
    commandSearch.open();
    try {
      expect(isReloadKey(new KeyboardEvent('keydown', { key: 'r' }))).toBe(false);
      expect(isGroupKey(new KeyboardEvent('keydown', { key: 'g' }))).toBe(false);
    } finally {
      commandSearch.close();
    }
    expect(isGroupKey(new KeyboardEvent('keydown', { key: 'g' }))).toBe(true);
  });
});
