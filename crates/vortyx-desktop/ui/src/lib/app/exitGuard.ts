import { get, writable } from 'svelte/store';
import type { CloseRequestedEvent, Window } from '@tauri-apps/api/window';
import type { ForwardStatePayload } from '#lib/backend/contract.ts';
import { tabs, type Tab } from '#lib/app/tabs.ts';
import { filesStore, type FilesSession } from '#lib/features/files/filesStore.ts';
import { tunnelStates } from '#lib/features/fleet/tunnelStates.ts';
import { recipeRun, type RecipeRun } from '#lib/features/recipes/recipes.ts';

// Quitting terminates every terminal, transfer, tunnel and snippet run in one go, so the
// app asks beforehand if any of them is live. `confirmQuit` is persisted
// the way the other UI prefs are (tauri-plugin-store + a localStorage mirror).
const STORAGE_KEY = 'vtx-confirm-quit';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'confirmQuit';

function readLocalCopy(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) !== 'false';
  } catch {
    return true; // No localStorage: asking is the default.
  }
}

function writeLocalCopy(on: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, String(on));
  } catch {
    // No localStorage (hardened webview): the copy in the store is the canonical one.
  }
}

async function writePrefsEntry(on: boolean): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, on);
    await store.save();
  } catch {
    // Outside Tauri (tests, vite preview): the localStorage mirror is enough.
  }
}

function createQuitGuard() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<boolean>(initial);
  let current = initial;
  let interacted = false;

  function apply(on: boolean, user: boolean): Promise<void> {
    current = on;
    setStore(on);
    writeLocalCopy(on);
    if (!user) return Promise.resolve();
    interacted = true;
    return writePrefsEntry(on);
  }

  return {
    subscribe,
    /** Resolves after saving: "Don't ask again" quits immediately afterwards, and must not lose it. */
    set: (on: boolean) => apply(on, true),
    toggle: () => void apply(!current, true),
    /** Sync with the canonical tauri-plugin-store value as soon as Tauri can be reached. */
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<boolean>(PREFS_ENTRY);
        if (!interacted && typeof saved === 'boolean') void apply(saved, false);
      } catch {
        // The store cannot be reached: retain the mirrored value.
      }
    }
  };
}

export const quitGuard = createQuitGuard();

export interface ActiveWork {
  terminals: number;
  transfers: number;
  tunnels: number;
  snippetRuns: number;
}

const TUNNEL_NOUN: ForwardStatePayload['kind'][] = ['connecting', 'up', 'retrying'];

/** What quitting would interrupt. A terminal tab that has ended is just a final screen. */
export function tallyActiveWork(
  list: Tab[],
  sftpSessions: Map<number, FilesSession>,
  tunnelStatuses: Map<string, ForwardStatePayload>,
  run: RecipeRun | null
): ActiveWork {
  return {
    terminals: list.filter(
      (s) => s.kind === 'terminal' && (s.status === 'connecting' || s.status === 'connected')
    ).length,
    // A queued upload or download counts as running: the core processes them one after another.
    transfers: [...sftpSessions.values()].filter(
      (s) => s.transfer || s.pending.some((op) => op.kind === 'upload' || op.kind === 'download')
    ).length,
    tunnels: [...tunnelStatuses.values()].filter((t) => TUNNEL_NOUN.includes(t.kind)).length,
    snippetRuns: run?.entries.some((e) => e.pending) ? 1 : 0
  };
}

/** "2 terminals, 1 transfer and 1 tunnel"; blank when nothing is live. */
export function summarizeActiveWork(work: ActiveWork): string {
  const parts = (
    [
      [work.terminals, 'terminal'],
      [work.transfers, 'transfer'],
      [work.tunnels, 'tunnel'],
      [work.snippetRuns, 'snippet run']
    ] as const
  )
    .filter(([n]) => n > 0)
    .map(([n, noun]) => `${n} ${noun}${n === 1 ? '' : 's'}`);
  if (parts.length < 2) return parts.join('');
  return `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}`;
}

/** Summary of the open question, or null if none is open. */
export const quitDialog = writable<string | null>(null);

/** Opens the question when quitting would interrupt something and the user wants to be asked;
 *  false means to quit immediately. Only one question at once: a second request finds it open. */
function requestQuit(): boolean {
  if (get(quitDialog) !== null) return true;
  if (!get(quitGuard)) return false;
  const summary = summarizeActiveWork(
    tallyActiveWork(get(tabs), get(filesStore), get(tunnelStates), get(recipeRun))
  );
  if (!summary) return false;
  quitDialog.set(summary);
  return true;
}

/** The close button of the window, ⌘⇧W, and the Quit of the tray or app menu, which first
 *  brings the window out. If not prevented, Tauri destroys the window and the app exits. */
export async function onWindowCloseRequested(event: CloseRequestedEvent, win: Window): Promise<void> {
  try {
    // The tray had already hidden it: that close leaves the app running.
    if (!(await win.isVisible())) return event.preventDefault();
    if (!requestQuit()) return;
    event.preventDefault();
    // A close from the taskbar or dock can hit a minimized window, and the question must be visible.
    await win.unminimize();
    await win.setFocus();
  } catch {
    // Never leave behind a window that cannot be closed: allow this one to close.
  }
}
