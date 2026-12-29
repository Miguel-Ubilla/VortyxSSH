// Controls for the undecorated window (Windows/Linux). All of it passes through
// the Tauri window API, loaded when needed: outside Tauri (vite preview, Playwright) there is
// no window to drive, and `drawsOwnControls` reports that, which hides the controls.
import { readable } from 'svelte/store';
import { onMacOS } from '#lib/shared/runtimeOs.ts';

// `metadata` is present solely in the real runtime, so an e2e stub of the internals doesn't count as one.
const insideTauri =
  typeof window !== 'undefined' &&
  (window as { __TAURI_INTERNALS__?: { metadata?: unknown } }).__TAURI_INTERNALS__?.metadata !== undefined;

export const drawsOwnControls = !onMacOS && insideTauri;

async function current() {
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  return getCurrentWindow();
}

export const minimizeWindow = async (): Promise<void> => (await current()).minimize();
export const toggleMaximizeWindow = async (): Promise<void> => (await current()).toggleMaximize();
// Passes through CloseRequested, so the quit guard and the tray still have a say.
export const closeWindow = async (): Promise<void> => (await current()).close();

/** Tells if the window is maximised; tracks resizes so the glyph can be swapped. */
export const maximized = readable(false, (set) => {
  if (!drawsOwnControls) return;
  let stop: (() => void) | undefined;
  let gone = false;
  void current()
    .then(async (win) => {
      const sync = async (): Promise<void> => {
        if (!gone) set(await win.isMaximized());
      };
      await sync();
      const off = await win.onResized(sync);
      if (gone) off();
      else stop = off;
    })
    .catch(() => {});
  return () => {
    gone = true;
    stop?.();
  };
});
