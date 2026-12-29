import { writable } from 'svelte/store';
import type { Health } from '#lib/ui/index.ts';

// The terminal/SFTP tabs that are open. Spawners add a row here.
// Ids come from a single monotonic space, so a closed tab's id is never reused and
// terminal/SFTP ids never clash anywhere in the frontend.
export type TabKind = 'terminal' | 'sftp';
// 'closed': the remote end terminated a terminal that had shown output; its tab remains readable.
export type TabStatus = 'connecting' | 'connected' | 'failed' | 'closed' | 'unknown';

/** Session state expressed on the shared server-state palette — a single source for every
 *  session dot (sidebar row + command palette), so the two never diverge. */
export const tabStatusDot: Record<TabStatus, Health> = {
  connecting: 'unknown',
  connected: 'ok',
  failed: 'crit',
  closed: 'off',
  unknown: 'unknown'
};

export interface Tab {
  id: number;
  kind: TabKind;
  hostName: string;
  status: TabStatus;
  /** The backend's public session id, assigned when `shell_attach` resolves. It is undefined during connecting; the id that crosses IPC is always this public id. */
  termId?: number;
}

/** The session label that is shown: only the host name. The type (terminal/SFTP) is already
 *  conveyed by the row's type icon, so the text remains compact and legible at any width. */
export function tabLabel(s: Tab): string {
  return s.hostName;
}

/** The accessible/tooltip label: host + type, so that hover and screen readers still
 *  communicate the connection type that the icon shows visually. */
export function tabTitle(s: Tab): string {
  return `${s.hostName} · ${s.kind}`;
}

function createTabs() {
  const { subscribe, update } = writable<Tab[]>([]);
  let nextId = 1;
  return {
    subscribe,
    spawn(kind: TabKind, hostName: string): Tab {
      const session: Tab = { id: nextId++, kind, hostName, status: 'connecting' };
      update((list) => [...list, session]);
      return session;
    },
    /** Store the backend public id when `shell_attach` resolves. */
    setTermId(id: number, termId: number): void {
      update((list) => list.map((s) => (s.id === id ? { ...s, termId } : s)));
    },
    /** Change the connection state of a session (it drives its status dot). */
    setStatus(id: number, status: TabStatus): void {
      update((list) => list.map((s) => (s.id === id ? { ...s, status } : s)));
    },
    close(id: number): void {
      update((list) => list.filter((s) => s.id !== id));
    }
  };
}

export const tabs = createTabs();
