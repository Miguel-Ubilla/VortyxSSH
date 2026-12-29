import { writable } from 'svelte/store';

export type Lang = 'en' | 'es';

const STORAGE_KEY = 'vtx-locale';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'locale';
const DEFAULT: Lang = 'en';

function coerceLang(value: unknown): Lang {
  return value === 'es' ? 'es' : DEFAULT;
}

function readLocalCopy(): Lang {
  try {
    return coerceLang(localStorage.getItem(STORAGE_KEY));
  } catch {
    return DEFAULT;
  }
}

function writeLocalCopy(value: Lang): void {
  try {
    localStorage.setItem(STORAGE_KEY, value);
  } catch {
    // No localStorage: tauri-plugin-store is the canonical copy.
  }
}

async function writePrefsEntry(value: Lang): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, value);
    await store.save();
  } catch {
    // Environment without Tauri.
  }
}

function createLangStore() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<Lang>(initial);
  let interacted = false;

  function apply(value: Lang, user: boolean): void {
    const next = coerceLang(value);
    setStore(next);
    writeLocalCopy(next);
    if (user) {
      interacted = true;
      void writePrefsEntry(next);
    }
  }

  return {
    subscribe,
    set: (value: Lang) => apply(value, true),
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<string>(PREFS_ENTRY);
        if (!interacted && (saved === 'en' || saved === 'es')) {
          apply(saved, false);
        }
      } catch {
        // Retain the mirrored value.
      }
    }
  };
}

export const lang = createLangStore();
