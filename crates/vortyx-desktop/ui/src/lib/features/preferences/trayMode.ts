import { writable } from 'svelte/store';
import type { TrayCapabilityPayload } from '#lib/backend/contract.ts';

// Minimizing and closing to the system tray. A UI pref stored the same way as the
// others (tauri-plugin-store + a localStorage mirror for first paint); the
// backend reacts to it only after `configure_tray` passes it along, which `driveTray`
// does at startup and upon each change.
export interface TrayMode {
  minimizeToTray: boolean;
  closeToTray: boolean;
}

const STORAGE_KEY = 'vtx-tray';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'tray';
const TRAY_OFF: TrayMode = { minimizeToTray: false, closeToTray: false };

/** Interpret a stored value permissively: everything other than a literal `true` counts as off. */
export function readTrayMode(value: unknown): TrayMode {
  const v = (value ?? {}) as Partial<Record<keyof TrayMode, unknown>>;
  return { minimizeToTray: v.minimizeToTray === true, closeToTray: v.closeToTray === true };
}

function readLocalCopy(): TrayMode {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw == null ? TRAY_OFF : readTrayMode(JSON.parse(raw));
  } catch {
    return TRAY_OFF;
  }
}

function writeLocalCopy(behavior: TrayMode): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(behavior));
  } catch {
    // localStorage is not available (hardened webview): the store copy is the canonical one.
  }
}

async function writePrefsEntry(behavior: TrayMode): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, behavior);
    await store.save();
  } catch {
    // Outside Tauri (tests, vite preview): the localStorage mirror is enough.
  }
}

function createTrayStore() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<TrayMode>(initial);
  let current = initial;
  let interacted = false;

  function apply(behavior: TrayMode, user: boolean): void {
    current = behavior;
    setStore(behavior);
    writeLocalCopy(behavior);
    if (user) {
      interacted = true;
      void writePrefsEntry(behavior);
    }
  }

  return {
    subscribe,
    /** Modify one or both settings, the way the user did. */
    update: (change: Partial<TrayMode>) => apply({ ...current, ...change }, true),
    /** Bring it in line with the canonical tauri-plugin-store value as soon as Tauri can be reached. */
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<unknown>(PREFS_ENTRY);
        if (!interacted && saved !== undefined) apply(readTrayMode(saved), false);
      } catch {
        // The store cannot be reached: retain the mirrored value.
      }
    }
  };
}

export const trayMode = createTrayStore();

/** What this desktop permits for the tray, per the backend's latest answer. It is assumed
 *  until the backend replies, so the settings do not flash a warning on every open. */
export const trayAvailability = writable<TrayCapabilityPayload>({ available: true, minimize: true });

/** Pass each value of the pref to the backend, which reports whether the tray exists.
 *  A disposer is returned. The command is injected so this remains unit-testable. */
export function syncTrayWithBackend(
  apply: (behavior: TrayMode) => Promise<TrayCapabilityPayload>,
  onError: (message: string) => void
): () => void {
  // Calls go one at a time, in sequence: two in flight might arrive in reverse order and
  // leave the backend with an older value than the switches display.
  let chain: Promise<void> = Promise.resolve();
  return trayMode.subscribe((behavior) => {
    chain = chain.then(() =>
      apply(behavior).then(
        (support) => trayAvailability.set(support),
        (e) => {
          // The icon never appeared, so there is nothing for the window to hide into.
          trayAvailability.set({ available: false, minimize: false });
          onError(e instanceof Error ? e.message : String(e));
        }
      )
    );
  });
}
