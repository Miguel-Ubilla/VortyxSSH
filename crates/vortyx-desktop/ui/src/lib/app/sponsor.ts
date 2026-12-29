import { writable } from 'svelte/store';

// Overlay for support/about (opened by the paper-plane button in the sidebar footer).
// A store holding a single flag, so the footer button and the modal at AppShell level
// share the open state, following the open/close pattern of the command palette. It
// is an overlay and not a Content entity, so the exactly-one-active invariant is
// never touched by it.
function createSponsorDialog() {
  const { subscribe, set } = writable(false);
  return {
    subscribe,
    open: () => set(true),
    close: () => set(false)
  };
}

export const sponsorDialog = createSponsorDialog();
