// Interface preferences live in the webview's own store (`settings.json`), which the engine
// cannot reach, so the frontend hands them over on export and takes them back on import.
// Only the keys below travel: a backup is untrusted input, and each preference validates
// what it reads when it hydrates.
const PREFS_FILE = 'settings.json';

export const BACKUP_UI_KEYS = [
  'theme',
  'locale',
  'terminalTheme',
  'terminalHighlight',
  'streamerMode',
  'refreshInterval',
  'tray',
  'confirmQuit',
  'dashboardView'
] as const;

/** Reads the interface preferences as JSON text, or `null` when there is nothing to save
 *  (or no Tauri store to read from). */
export async function collectUiPrefs(): Promise<string | null> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    const found: Record<string, unknown> = {};
    for (const key of BACKUP_UI_KEYS) {
      const value = await store.get<unknown>(key);
      if (value !== undefined) found[key] = value;
    }
    return Object.keys(found).length > 0 ? JSON.stringify(found) : null;
  } catch {
    return null;
  }
}

/** Keeps the known keys of the preferences found in a backup; anything else is dropped. */
export function pickUiPrefs(text: string | null): Record<string, unknown> {
  if (!text) return {};
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return {};
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return {};
  const source = parsed as Record<string, unknown>;
  const picked: Record<string, unknown> = {};
  for (const key of BACKUP_UI_KEYS) {
    if (source[key] !== undefined) picked[key] = source[key];
  }
  return picked;
}

/** Writes the preferences of a backup to the store. Returns how many were written. The
 *  stores read them again when the page reloads. */
export async function applyUiPrefs(text: string | null): Promise<number> {
  const picked = pickUiPrefs(text);
  const entries = Object.entries(picked);
  if (entries.length === 0) return 0;
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    for (const [key, value] of entries) await store.set(key, value);
    await store.save();
    return entries.length;
  } catch {
    return 0;
  }
}
