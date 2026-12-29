import { writable } from 'svelte/store';

// Auto-refresh interval for metrics, in seconds. It is a UI preference —
// saved through tauri-plugin-store plus a localStorage mirror, just like the sidebar
// collapse / theme ("UI prefs use tauri-plugin-store directly, no bespoke Rust
// command"). The frontend triggers an immediate `resample_metrics` at this rate; the
// backend runs its own baseline poll, so this sets a floor on how *fresh* the
// dashboard remains rather than acting as a throttle.
const STORAGE_KEY = 'vtx-refresh-interval';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'refreshInterval';

/** Intervals available on the settings screen, in seconds. */
export const POLL_CHOICES = [10, 30, 60, 120, 300] as const;
const DEFAULT_SECONDS = 30;

/** Turn any stored or typed value into a reasonable positive interval (seconds). */
export function sanitizeSeconds(value: unknown): number {
  const n = typeof value === 'number' ? value : Number(value);
  return Number.isFinite(n) && n >= 1 ? Math.round(n) : DEFAULT_SECONDS;
}

function readLocalCopy(): number {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw == null ? DEFAULT_SECONDS : sanitizeSeconds(raw);
  } catch {
    return DEFAULT_SECONDS;
  }
}

function writeLocalCopy(seconds: number): void {
  try {
    localStorage.setItem(STORAGE_KEY, String(seconds));
  } catch {
    // No localStorage (hardened webview): the store's copy is the canonical one.
  }
}

async function writePrefsEntry(seconds: number): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, seconds);
    await store.save();
  } catch {
    // Outside Tauri (tests, vite preview): the localStorage mirror is enough.
  }
}

function createPollInterval() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<number>(initial);
  let interacted = false;

  function apply(seconds: number, user: boolean): void {
    const value = sanitizeSeconds(seconds);
    setStore(value);
    writeLocalCopy(value);
    if (user) {
      interacted = true;
      void writePrefsEntry(value);
    }
  }

  return {
    subscribe,
    set: (seconds: number) => apply(seconds, true),
    /** Sync with the canonical tauri-plugin-store value as soon as Tauri can be reached. */
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<number>(PREFS_ENTRY);
        if (!interacted && typeof saved === 'number') apply(saved, false);
      } catch {
        // Can't reach the store: stay with the mirrored value.
      }
    }
  };
}

export const pollInterval = createPollInterval();

/** Runs `refresh` at the current interval, re-arming whenever that interval changes.
 *  Returns a disposer. It has no dependency on the ipc layer, so it remains
 *  unit-testable — the layout supplies the real `resample_metrics` call. */
export function runPollLoop(
  refresh: () => void,
  setInterval_: typeof setInterval = setInterval,
  clearInterval_: typeof clearInterval = clearInterval
): () => void {
  let timer: ReturnType<typeof setInterval> | undefined;
  const unsub = pollInterval.subscribe((seconds) => {
    if (timer !== undefined) clearInterval_(timer);
    timer = setInterval_(refresh, sanitizeSeconds(seconds) * 1000);
  });
  return () => {
    unsub();
    if (timer !== undefined) clearInterval_(timer);
  };
}
