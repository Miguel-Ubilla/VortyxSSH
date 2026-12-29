import { writable } from 'svelte/store';

const STORAGE_KEY = 'vtx-terminal-highlight';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'terminalHighlight';
const DEFAULT_ON = true;

function readLocalCopy(): boolean {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw == null ? DEFAULT_ON : raw === 'true';
  } catch {
    return DEFAULT_ON;
  }
}

function writeLocalCopy(value: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, String(value));
  } catch {
    // localStorage is not available: tauri-plugin-store is the canonical source.
  }
}

async function writePrefsEntry(value: boolean): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, value);
    await store.save();
  } catch {
    // Environment without Tauri.
  }
}

function createSyntaxColoring() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<boolean>(initial);
  let current = initial;
  let interacted = false;

  function apply(value: boolean, user: boolean): void {
    current = value;
    setStore(value);
    writeLocalCopy(value);
    if (user) {
      interacted = true;
      void writePrefsEntry(value);
    }
  }

  return {
    subscribe,
    set: (value: boolean) => apply(value, true),
    toggle: () => apply(!current, true),
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<boolean>(PREFS_ENTRY);
        if (!interacted && typeof saved === 'boolean') {
          apply(saved, false);
        }
      } catch {
        // Retain the mirrored value.
      }
    }
  };
}

export const syntaxColoring = createSyntaxColoring();
