import { describe, expect, it } from 'vitest';
import {
  splitIntoChunks,
  dismissesEndedTab,
  WRITE_CHUNK_BYTES,
  isCopyChord,
  remapLayout,
  type KeyStroke
} from '#lib/features/console/input.ts';

const seq = (n: number) => new Uint8Array(Array.from({ length: n }, (_, i) => i & 0xff));

const press = (over: Partial<KeyStroke>): KeyStroke => ({
  type: 'keydown',
  key: 'C',
  code: 'KeyC',
  keyCode: 67,
  ctrlKey: true,
  shiftKey: true,
  altKey: false,
  metaKey: false,
  isComposing: false,
  ...over
});

describe('isCopyShortcut — Ctrl+Shift+C copies on Windows and Linux', () => {
  it('copies on Ctrl+Shift+C, whichever case the key reports', () => {
    expect(isCopyChord(press({}), false)).toBe(true);
    expect(isCopyChord(press({ key: 'c' }), false)).toBe(true);
  });

  it('copies on the same physical key under a non-Latin layout', () => {
    // The letter the C key produces on a Russian layout, with the keyCode WebKitGTK gives it.
    expect(isCopyChord(press({ key: '\u0421', keyCode: 0 }), false)).toBe(true);
  });

  it('follows the letter, not the key, on a Latin layout like Dvorak', () => {
    expect(isCopyChord(press({ key: 'J', code: 'KeyC' }), false)).toBe(false);
    expect(isCopyChord(press({ key: 'C', code: 'KeyI' }), false)).toBe(true);
    // A Latin letter carrying a diacritic on the C key remains that same letter.
    expect(isCopyChord(press({ key: '\u00e7', code: 'KeyC' }), false)).toBe(false);
  });

  it('leaves bare Ctrl+C to the shell as ^C', () => {
    expect(isCopyChord(press({ shiftKey: false, key: 'c' }), false)).toBe(false);
  });

  it('leaves Ctrl+Shift+V, other keys and extra modifiers alone', () => {
    expect(isCopyChord(press({ key: 'V', code: 'KeyV' }), false)).toBe(false);
    expect(isCopyChord(press({ altKey: true }), false)).toBe(false);
    expect(isCopyChord(press({ metaKey: true }), false)).toBe(false);
  });

  it('acts on keydown only, and never mid-composition', () => {
    expect(isCopyChord(press({ type: 'keyup' }), false)).toBe(false);
    expect(isCopyChord(press({ type: 'keypress' }), false)).toBe(false);
    expect(isCopyChord(press({ isComposing: true }), false)).toBe(false);
    expect(isCopyChord(press({ key: 'Process', keyCode: 229 }), false)).toBe(false);
  });

  it('does nothing on macOS, where Cmd+C already copies', () => {
    expect(isCopyChord(press({}), true)).toBe(false);
  });
});

describe('closesEndedTab — Enter or Esc dismisses a tab whose session ended', () => {
  const key = (k: string, over: Partial<KeyStroke> = {}): KeyStroke =>
    press({ key: k, code: k, keyCode: 13, ctrlKey: false, shiftKey: false, ...over });

  it('closes on a bare Enter or Esc', () => {
    expect(dismissesEndedTab(key('Enter'))).toBe(true);
    expect(dismissesEndedTab(key('Escape'))).toBe(true);
  });

  it('leaves other keys and modified chords alone', () => {
    expect(dismissesEndedTab(key('a'))).toBe(false);
    expect(dismissesEndedTab(key('Enter', { shiftKey: true }))).toBe(false);
    expect(dismissesEndedTab(key('Enter', { ctrlKey: true }))).toBe(false);
    expect(dismissesEndedTab(key('Escape', { altKey: true }))).toBe(false);
    expect(dismissesEndedTab(key('Enter', { metaKey: true }))).toBe(false);
  });

  it('ignores the keypress/keyup halves and IME composition', () => {
    expect(dismissesEndedTab(key('Enter', { type: 'keyup' }))).toBe(false);
    expect(dismissesEndedTab(key('Enter', { type: 'keypress' }))).toBe(false);
    // An Enter that commits a composition is the IME's.
    expect(dismissesEndedTab(key('Enter', { isComposing: true }))).toBe(false);
    expect(dismissesEndedTab(key('Enter', { keyCode: 229 }))).toBe(false);
  });
});

// WebKitGTK under a Russian layout: the key is Cyrillic, keyCode is 0, and the code is Latin.
const cyrillic = (code: string, over: Partial<KeyStroke> = {}): KeyStroke =>
  press({ key: '\u0441', code, keyCode: 0, shiftKey: false, ...over });

describe('layoutFallback — Ctrl chords under a non-Latin layout on WebKitGTK', () => {
  it('sends the control character of the physical letter key', () => {
    expect(remapLayout(cyrillic('KeyC'))).toEqual({ kind: 'control', data: '\x03' });
    expect(remapLayout(cyrillic('KeyD'))).toEqual({ kind: 'control', data: '\x04' });
    expect(remapLayout(cyrillic('KeyZ'))).toEqual({ kind: 'control', data: '\x1a' });
    expect(remapLayout(cyrillic('KeyA'))).toEqual({ kind: 'control', data: '\x01' });
  });

  it("covers Ctrl+[ (vi's escape) and the other punctuation chords xterm knows", () => {
    expect(remapLayout(cyrillic('BracketLeft'))).toEqual({ kind: 'control', data: '\x1b' });
    expect(remapLayout(cyrillic('Backslash'))).toEqual({ kind: 'control', data: '\x1c' });
    expect(remapLayout(cyrillic('BracketRight'))).toEqual({ kind: 'control', data: '\x1d' });
  });

  it('pastes on Ctrl+Shift+V, the chord the webview no longer sees', () => {
    expect(remapLayout(cyrillic('KeyV', { shiftKey: true }))).toEqual({ kind: 'paste' });
    expect(remapLayout(cyrillic('KeyC', { shiftKey: true }))).toBeNull();
  });

  it('stays out of the way wherever the keyCode is known', () => {
    // Latin layouts report one, and so does every other webview, even under Cyrillic.
    expect(remapLayout(press({ key: 'c', shiftKey: false, keyCode: 67 }))).toBeNull();
    expect(remapLayout(cyrillic('KeyV', { shiftKey: true, keyCode: 86 }))).toBeNull();
  });

  it('leaves a Latin layout its own letters, even the ones WebKitGTK cannot name', () => {
    // German Ü on the [ key, Spanish Ç on the \ key, a dead key, Turkish dotless i: keyCode
    // is 0 there too, but the chord must not turn into ESC, SIGQUIT's FS or ^I.
    expect(remapLayout(cyrillic('BracketLeft', { key: '\u00fc' }))).toBeNull();
    expect(remapLayout(cyrillic('Backslash', { key: '\u00e7' }))).toBeNull();
    expect(remapLayout(cyrillic('BracketRight', { key: 'Dead' }))).toBeNull();
    expect(remapLayout(cyrillic('KeyI', { key: '\u0131' }))).toBeNull();
    expect(remapLayout(cyrillic('KeyV', { key: '\u00dc', shiftKey: true }))).toBeNull();
  });

  it('works for any non-Latin script, not just Cyrillic', () => {
    // A Greek sigma typed on the C key.
    expect(remapLayout(cyrillic('KeyC', { key: '\u03c3' }))).toEqual({
      kind: 'control',
      data: '\x03'
    });
  });

  it('leaves plain keys, other modifiers, key-up and compositions alone', () => {
    expect(remapLayout(cyrillic('KeyC', { ctrlKey: false }))).toBeNull();
    expect(remapLayout(cyrillic('KeyC', { altKey: true }))).toBeNull();
    expect(remapLayout(cyrillic('KeyC', { metaKey: true }))).toBeNull();
    expect(remapLayout(cyrillic('KeyC', { type: 'keyup' }))).toBeNull();
    expect(remapLayout(cyrillic('KeyC', { isComposing: true }))).toBeNull();
    expect(remapLayout(cyrillic('Digit1'))).toBeNull();
  });
});

describe('chunkBytes — bounded terminal input', () => {
  it('yields nothing for empty input', () => {
    expect(splitIntoChunks(new Uint8Array(0))).toEqual([]);
  });

  it('yields a single slice for input at or below the cap (the keystroke path)', () => {
    expect(splitIntoChunks(seq(1), 8)).toHaveLength(1);
    expect(splitIntoChunks(seq(8), 8)).toHaveLength(1);
    expect(splitIntoChunks(seq(8), 8)[0]).toHaveLength(8);
  });

  it('splits a large paste into ordered <=size slices that reassemble to the input', () => {
    const data = seq(21);
    const chunks = splitIntoChunks(data, 8);
    expect(chunks.map((c) => c.length)).toEqual([8, 8, 5]);
    expect(chunks.every((c) => c.length <= 8)).toBe(true);
    expect(new Uint8Array(chunks.flatMap((c) => [...c]))).toEqual(data);
  });

  it('splits an exact multiple into full slices only', () => {
    expect(splitIntoChunks(seq(16), 8).map((c) => c.length)).toEqual([8, 8]);
  });

  it('defaults to the INPUT_CHUNK cap', () => {
    expect(splitIntoChunks(seq(WRITE_CHUNK_BYTES + 1)).map((c) => c.length)).toEqual([WRITE_CHUNK_BYTES, 1]);
  });
});
