import { writable } from 'svelte/store';

// Modal dialogs currently open, oldest first. Escape is answered by the newest alone, and
// the keyboard goes to a terminal only when no modal is open.
export const modalFlags = writable<symbol[]>([]);
