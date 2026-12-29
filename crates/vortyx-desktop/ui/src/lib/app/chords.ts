import { get } from 'svelte/store';
import { modalFlags } from '#lib/app/modalFlags.ts';
import { commandSearch } from '#lib/app/commandSearch.ts';
import { onMacOS } from '#lib/shared/runtimeOs.ts';

/** Chord for the command palette: ⌘K / Ctrl+K. It triggers whatever has focus, making the
 *  palette reachable from any place (its own input included); key auto-repeat and
 *  Alt-composed variants remain ignored. */
export function isSearchChord(e: KeyboardEvent): boolean {
  if (e.repeat || e.altKey || e.isComposing) return false;
  return (e.metaKey || e.ctrlKey) && (e.key === 'k' || e.key === 'K');
}

/** Chord for closing a tab on macOS: ⌘W. The app menu does not claim it; outside macOS,
 *  Ctrl+W remains the shell's delete-word. The physical key is used only if the layout
 *  gives no ASCII character at that spot: on AZERTY that is ⌘Z, on Dvorak ⌘, — yet on
 *  Greek it is ⌘W. */
export function isTabCloseChord(e: KeyboardEvent): boolean {
  if (e.repeat || e.altKey || e.ctrlKey || e.shiftKey || e.isComposing || !e.metaKey) return false;
  return e.key === 'w' || e.key === 'W' || (e.code === 'KeyW' && !/^[\x21-\x7e]$/.test(e.key));
}

/** Chord for streamer mode: ⌘⇧S / Ctrl+Shift+S. Like the palette's, it triggers whatever
 *  has focus, so addresses get hidden instantly wherever the user happens to be. With a
 *  non-Latin layout (or when WebKitGTK names no key) the physical key decides. */
export function isPrivacyChord(e: KeyboardEvent): boolean {
  if (e.repeat || e.altKey || e.isComposing || !e.shiftKey || !(e.metaKey || e.ctrlKey)) return false;
  return e.key === 's' || e.key === 'S' || (e.code === 'KeyS' && !/^[a-z]$/i.test(e.key));
}

export const searchChordLabel = onMacOS ? '⌘K' : 'Ctrl+K';

export const privacyChordLabel = onMacOS ? '⌘⇧S' : 'Ctrl+Shift+S';

/** Dashboard hotkey made of a bare letter, with no modifier. It is ignored while typing in
 *  an editable surface, so no keystroke gets swallowed, and while a modal or the command
 *  palette is open, so the view behind them never changes. Terminal input is never
 *  disturbed, since the dashboard — the sole mounter of this listener — is unmounted
 *  as soon as any session is active. */
function isFleetKey(e: KeyboardEvent, letter: string): boolean {
  if (e.repeat || e.metaKey || e.ctrlKey || e.altKey || e.isComposing) return false;
  // Autofill dispatches keydown events that carry no key.
  if (e.key?.toLowerCase() !== letter || get(modalFlags).length > 0 || get(commandSearch).open) return false;
  const t = e.target as HTMLElement | null;
  return !t?.isContentEditable && !/^(input|textarea|select)$/i.test(t?.tagName ?? '');
}

/** Hotkey (`r`) for refreshing metrics. */
export function isReloadKey(e: KeyboardEvent): boolean {
  return isFleetKey(e, 'r');
}

/** Hotkey (`g`) for grouping by tag. */
export function isGroupKey(e: KeyboardEvent): boolean {
  return isFleetKey(e, 'g');
}
