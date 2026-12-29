import { writable } from 'svelte/store';

// The single entity that Content displays: either a selector screen or one
// session, never the two together. This store is the only writer of "what's active", so
// the exactly-one-active invariant holds by construction — a new active value replaces
// the earlier one regardless of its kind. Switching to a selector deactivates any session;
// activating a session, in turn, deactivates the selectors.
export type ActiveTarget =
  | { kind: 'dashboard' }
  | { kind: 'keys' }
  | { kind: 'snippets' }
  | { kind: 'settings' }
  | { kind: 'session'; id: number };

function createTargetStore() {
  const { subscribe, set } = writable<ActiveTarget>({ kind: 'dashboard' });
  return {
    subscribe,
    selectDashboard: () => set({ kind: 'dashboard' }),
    selectKeys: () => set({ kind: 'keys' }),
    selectSnippets: () => set({ kind: 'snippets' }),
    selectSettings: () => set({ kind: 'settings' }),
    activateSession: (id: number) => set({ kind: 'session', id })
  };
}

export const activeTarget = createTargetStore();
