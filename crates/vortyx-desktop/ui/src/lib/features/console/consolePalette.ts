import { writable } from 'svelte/store';

export type ConsolePaletteId =
  'auto' | 'termius-green' | 'dracula' | 'tokyo-night' | 'nord' | 'gruvbox' | 'matrix';

const STORAGE_KEY = 'vtx-terminal-theme';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'terminalTheme';
const DEFAULT_PALETTE: ConsolePaletteId = 'auto';

const KNOWN_PALETTES: ReadonlySet<string> = new Set<ConsolePaletteId>([
  'auto',
  'termius-green',
  'dracula',
  'tokyo-night',
  'nord',
  'gruvbox',
  'matrix'
]);

function coercePalette(value: unknown): ConsolePaletteId {
  return typeof value === 'string' && KNOWN_PALETTES.has(value)
    ? (value as ConsolePaletteId)
    : DEFAULT_PALETTE;
}

function readLocalCopy(): ConsolePaletteId {
  try {
    return coercePalette(localStorage.getItem(STORAGE_KEY));
  } catch {
    return DEFAULT_PALETTE;
  }
}

function writeLocalCopy(value: ConsolePaletteId): void {
  try {
    localStorage.setItem(STORAGE_KEY, value);
  } catch {
    // No localStorage: tauri-plugin-store is the canonical source.
  }
}

async function writePrefsEntry(value: ConsolePaletteId): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, value);
    await store.save();
  } catch {
    // Environment without Tauri.
  }
}

function createConsolePalette() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<ConsolePaletteId>(initial);
  let interacted = false;

  function apply(value: ConsolePaletteId, user: boolean): void {
    const next = coercePalette(value);
    setStore(next);
    writeLocalCopy(next);
    if (user) {
      interacted = true;
      void writePrefsEntry(next);
    }
  }

  return {
    subscribe,
    set: (value: ConsolePaletteId) => apply(value, true),
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<string>(PREFS_ENTRY);
        if (!interacted && saved && KNOWN_PALETTES.has(saved)) {
          apply(saved as ConsolePaletteId, false);
        }
      } catch {
        // Stay with the mirrored value.
      }
    }
  };
}

export const consolePalette = createConsolePalette();
