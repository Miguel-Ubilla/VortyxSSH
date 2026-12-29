import { writable } from 'svelte/store';

/** Time (ms) an error shown in the status bar remains there before it clears itself. */
export const FAULT_TTL_MS = 8000;

/** The most recent error shown in the status bar. It clears automatically after
 *  `ERROR_TTL_MS`, letting the bar go back to the host summary rather than holding on to a
 *  resolved error for the entire session; a new error restarts the window, and `set(null)`
 *  clears it immediately. */
function createFaultBanner() {
  const { subscribe, set } = writable<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;

  return {
    subscribe,
    set(message: string | null): void {
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      set(message);
      if (message) {
        timer = setTimeout(() => {
          timer = undefined;
          set(null);
        }, FAULT_TTL_MS);
        // Node's timers keep the test event loop running; avoid holding it open (does
        // nothing in the webview, where timers lack `unref`).
        (timer as { unref?: () => void }).unref?.();
      }
    }
  };
}

export const faultBanner = createFaultBanner();
