// Input for the terminal travels through `shell_send` as a `number[]`. One enormous
// paste would be serialized as a single giant array on the main thread and freeze the UI,
// so the view cuts it into bounded chunks and awaits every one (yielding in between). What
// follows is only the pure split; ordered dispatch belongs to the view. The Ctrl chords
// that xterm cannot handle on its own — the copy shortcut, and the ones WebKitGTK leaves
// unnamed under a non-Latin layout — are also resolved here, ahead of xterm converting
// the key into input.

/** Byte cap for each write. Small enough that serializing one chunk's `number[]` goes
 *  unnoticed, so a paste of several MB streams with no visible stall. */
export const WRITE_CHUNK_BYTES = 8192;

/** The key event fields that these chords inspect, letting tests supply plain objects. */
export type KeyStroke = Pick<
  KeyboardEvent,
  'type' | 'key' | 'code' | 'keyCode' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'metaKey' | 'isComposing'
>;

/** A letter from a non-Latin script (Cyrillic, Greek, Hebrew…): the only case in which the
 *  physical key, rather than the letter, identifies a Ctrl chord. A Latin letter carrying a
 *  diacritic (ü, å, ç) or a dead key retains its own meaning. */
function isNonLatinLetter(key: string): boolean {
  return /^\p{L}$/u.test(key) && !/\p{Script=Latin}/u.test(key);
}

/** Ctrl+Shift+C on Windows and Linux, like GNOME Terminal and Windows Terminal: a plain
 *  Ctrl+C must remain ^C. macOS requires nothing — there Cmd+C copies via the Edit menu.
 *  The webview pastes Ctrl+Shift+V natively, apart from where `layoutFallback` takes over. */
export function isCopyChord(e: KeyStroke, mac: boolean): boolean {
  // The keydown that begins an IME composition is flagged by keyCode 229.
  if (mac || e.type !== 'keydown' || e.isComposing || e.keyCode === 229) return false;
  if (e.altKey || e.metaKey || !e.ctrlKey || !e.shiftKey) return false;
  // The physical key substitutes only when the layout places a non-Latin letter on it, so
  // a Cyrillic layout copies with the same keys while a J from Dvorak in that spot remains a J.
  return e.key === 'c' || e.key === 'C' || (e.code === 'KeyC' && isNonLatinLetter(e.key));
}

/** Enter or Esc, with no modifiers and outside an IME composition: the keys that close a
 *  tab whose session has ended. */
export function dismissesEndedTab(e: KeyStroke): boolean {
  if (e.type !== 'keydown' || e.isComposing || e.keyCode === 229) return false;
  if (e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return false;
  return e.key === 'Enter' || e.key === 'Escape';
}

/** The meaning of a Ctrl chord when WebKitGTK is unable to tell. With a non-Latin layout it
 *  reports keyCode 0 for letters, hence xterm sends nothing for Ctrl+C and the
 *  webview's own Ctrl+Shift+V never triggers; the physical key makes the call instead, like
 *  GNOME Terminal. Any other webview reports a Latin keyCode and has no need for this. */
export type LayoutRemap = { kind: 'control'; data: string } | { kind: 'paste' } | null;

// Punctuation Ctrl chords that xterm maps through keyCode: ESC (Ctrl+[, vi's escape), FS, GS.
// A non-Latin layout also places letters on these keys (х, ъ on a Russian one).
const CTRL_PUNCT_MAP: Record<string, string> = {
  BracketLeft: '\x1b',
  Backslash: '\x1c',
  BracketRight: '\x1d'
};

export function remapLayout(e: KeyStroke): LayoutRemap {
  if (e.type !== 'keydown' || e.keyCode !== 0 || e.isComposing) return null;
  if (!e.ctrlKey || e.altKey || e.metaKey || !isNonLatinLetter(e.key)) return null;
  if (e.shiftKey) return e.code === 'KeyV' ? { kind: 'paste' } : null;
  const letter = /^Key([A-Z])$/.exec(e.code);
  if (letter) return { kind: 'control', data: String.fromCharCode(letter[1].charCodeAt(0) - 64) };
  const punctuation = CTRL_PUNCT_MAP[e.code];
  return punctuation ? { kind: 'control', data: punctuation } : null;
}

/** Cut `data` into slices of <=`size`, keeping the order. Empty input gives nothing; input
 *  at or under the cap gives one slice (the usual keystroke path). */
export function splitIntoChunks(data: Uint8Array, size: number = WRITE_CHUNK_BYTES): Uint8Array[] {
  if (data.length <= size) return data.length ? [data] : [];
  const chunks: Uint8Array[] = [];
  for (let i = 0; i < data.length; i += size) {
    chunks.push(data.subarray(i, i + size));
  }
  return chunks;
}
