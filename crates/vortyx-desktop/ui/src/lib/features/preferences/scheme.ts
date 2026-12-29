import { writable } from 'svelte/store';

// Source of truth, on the app side, for the active theme. Toggling it changes
// `data-theme` on the document root — all CSS-variable surfaces follow — and then
// saves the choice (tauri-plugin-store is canonical, with a localStorage mirror
// for the no-FOUC boot) and sets the native window decorations to match.
export type ColorScheme = 'light' | 'dark';

const STORAGE_KEY = 'vtx-theme';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'theme';

/** Theme that the app.html no-FOUC script has already painted, so that the store
 *  matches the first frame. Falls back to dark. */
function appliedScheme(): ColorScheme {
  if (typeof document !== 'undefined') {
    const attr = document.documentElement.getAttribute('data-theme');
    if (attr === 'light' || attr === 'dark') return attr;
  }
  return 'dark';
}

function setSchemeAttribute(theme: ColorScheme): void {
  if (typeof document !== 'undefined') {
    document.documentElement.setAttribute('data-theme', theme);
  }
}

function writeLocalCopy(theme: ColorScheme): void {
  try {
    localStorage.setItem(STORAGE_KEY, theme);
  } catch {
    // No localStorage (hardened webview): the store's copy is the canonical one.
  }
}

async function writePrefsEntry(theme: ColorScheme): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, theme);
    await store.save();
  } catch {
    // Outside Tauri (tests, vite preview): the localStorage mirror is enough.
  }
}

async function syncWindowChrome(theme: ColorScheme): Promise<void> {
  try {
    const { getCurrentWindow } = await import('@tauri-apps/api/window');
    await getCurrentWindow().setTheme(theme);
  } catch {
    // There is no native window (tests, vite preview): nothing to track.
  }
}

function createSchemeStore() {
  const painted = appliedScheme();
  const { subscribe, set: setStore } = writable<ColorScheme>(painted);
  let current = painted;
  let interacted = false;

  // `user` flags an intentional toggle: it writes to the canonical store and stops a
  // late hydrate from undoing it. localStorage gets mirrored in both cases, hence the
  // no-FOUC boot reads the real theme on the next launch — including when hydrate
  // fixed a stale/evicted mirror.
  function apply(theme: ColorScheme, user: boolean): void {
    current = theme;
    setSchemeAttribute(theme);
    setStore(theme);
    writeLocalCopy(theme);
    if (user) {
      interacted = true;
      void writePrefsEntry(theme);
    }
    void syncWindowChrome(theme);
  }

  return {
    subscribe,
    set: (theme: ColorScheme) => apply(theme, true),
    toggle: () => apply(current === 'dark' ? 'light' : 'dark', true),
    /** Sync with the canonical tauri-plugin-store value as soon as the Tauri API can
     *  be reached (invoked from the layout's onMount). */
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<ColorScheme>(PREFS_ENTRY);
        // Do nothing if the user picked something while the async load ran (no overwrite).
        if (!interacted && (saved === 'light' || saved === 'dark')) apply(saved, false);
      } catch {
        // Can't reach the store: stay with the painted/localStorage theme.
      }
    }
  };
}

export const colorScheme = createSchemeStore();
