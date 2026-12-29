import { writable } from 'svelte/store';
import type { LinkStatePayload, HostPayload } from '#lib/backend/contract.ts';
import type { Health } from '#lib/ui/index.ts';
import { uniqueByName } from '#lib/features/fleet/inventory.ts';
import type { Tab } from '#lib/app/tabs.ts';

// The ⌘K overlay and the host-picker are a single component in two modes: `navigate` lists
// open sessions + hosts (jump to a session, or open a host); `pickHost` is scoped to
// "pick a host for this action" and hands the choice back to its caller.
export type SearchMode = 'navigate' | 'pickHost';

// A row that can be selected. Sessions and commands appear only in the navigator; the
// picker shows hosts only.
export type SearchEntry =
  { kind: 'session'; session: Tab } | { kind: 'host'; host: HostPayload } | ActionEntry;

type ActionEntry = { kind: 'command'; id: 'toggle-streamer'; label: string };

const ACTIONS: ActionEntry[] = [{ kind: 'command', id: 'toggle-streamer', label: 'Toggle streamer mode' }];

function hostSearchText(h: HostPayload): string {
  return `${h.name} ${h.hostname} ${h.user} ${h.tags.join(' ')}`.toLowerCase();
}

function sessionSearchText(s: Tab): string {
  return `${s.hostName} ${s.kind}`.toLowerCase();
}

// Every whitespace-separated token has to appear (AND), so "web prod" narrows to a host
// tagged prod and named web-* — an empty query keeps everything.
function matchesQuery(haystack: string, query: string): boolean {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((token) => haystack.includes(token));
}

/** The rows for the current mode, filtered and ordered: sessions, hosts, then commands (the
 *  picker keeps only the hosts). The order follows the stores so the list stays stable. */
export function searchEntries(
  mode: SearchMode,
  hosts: HostPayload[],
  sessions: Tab[],
  query: string
): SearchEntry[] {
  // One row per name, the first one: a session opens a name on its first host, so a second
  // row would open that one as well. Deduplicated before the query, so no search shows the twin.
  const hostRows: SearchEntry[] = uniqueByName(hosts)
    .filter((h) => matchesQuery(hostSearchText(h), query))
    .map((host) => ({ kind: 'host', host }));
  if (mode === 'pickHost') return hostRows;
  const sessionRows: SearchEntry[] = sessions
    .filter((s) => matchesQuery(sessionSearchText(s), query))
    .map((session) => ({ kind: 'session', session }));
  const commandRows = ACTIONS.filter((c) => matchesQuery(c.label.toLowerCase(), query));
  return [...sessionRows, ...hostRows, ...commandRows];
}

/** A stable key for the current result set — the identity and order of its rows, but not
 *  volatile fields such as the live status of a session. The palette resets its highlight
 *  only when this changes, so a background status flip (which mints fresh item objects
 *  with the same ids) never snaps the selection back to the top mid-navigation. */
export function entriesSignature(items: SearchEntry[]): string {
  return items.map(entryKey).join('\u0000');
}

function entryKey(it: SearchEntry): string {
  switch (it.kind) {
    case 'session':
      return `s:${it.session.id}`;
    case 'host':
      return `h:${it.host.name}`;
    case 'command':
      return `c:${it.id}`;
  }
}

/** Moves the selection by `delta`, wrapping at both ends; an empty list stays at 0. */
export function stepIndex(current: number, delta: number, length: number): number {
  if (length === 0) return 0;
  return (((current + delta) % length) + length) % length;
}

// A host reference displays its connection state as a dot, mapped to the shared
// server-state palette. Connecting/not-yet-probed stay neutral; a failed host reads
// offline, matching the offline bucket of the status-bar summary.
export function hostDotStatus(status: LinkStatePayload | undefined): Health {
  switch (status?.kind) {
    case 'connected':
      return 'ok';
    case 'failed':
      return 'off';
    default:
      return 'unknown';
  }
}

export interface SearchState {
  open: boolean;
  mode: SearchMode;
}

function createSearchStore() {
  const { subscribe, set } = writable<SearchState>({ open: false, mode: 'navigate' });
  // A pending `pickHost()` resolver. Every open/close settles it exactly once so that a
  // caller is never left hanging when the user switches to the navigator or dismisses the
  // picker.
  let pending: ((host: HostPayload | null) => void) | null = null;

  function settle(host: HostPayload | null): void {
    const resolve = pending;
    pending = null;
    resolve?.(host);
  }

  return {
    subscribe,
    /** ⌘K navigator: jump to an open session, or open a host. */
    open(): void {
      settle(null);
      set({ open: true, mode: 'navigate' });
    },
    /** Action-scoped host picker; resolves with the chosen host, or null when dismissed. */
    pickHost(): Promise<HostPayload | null> {
      settle(null);
      set({ open: true, mode: 'pickHost' });
      return new Promise((resolve) => (pending = resolve));
    },
    /** Picker mode: give the chosen host back to the caller and close. */
    choose(host: HostPayload): void {
      settle(host);
      set({ open: false, mode: 'navigate' });
    },
    close(): void {
      settle(null);
      set({ open: false, mode: 'navigate' });
    }
  };
}

export const commandSearch = createSearchStore();
