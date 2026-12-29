import { derived, writable } from 'svelte/store';
import type { PassphraseNeeded } from '#lib/backend/contract.ts';

// Encrypted keys that await a passphrase, oldest first, with one entry for each key: all
// hosts that share a key are served by a single unlock. The dialog displays the first.
export const unlockQueue = writable<PassphraseNeeded[]>([]);

export const unlockPrompt = derived(unlockQueue, (queue) => queue[0] ?? null);

/** Add a prompt to the queue unless its key is already waiting. Side-effect-free so the router can test it. */
export function requestUnlock(queue: PassphraseNeeded[], next: PassphraseNeeded): PassphraseNeeded[] {
  return queue.some((p) => p.keyPath === next.keyPath) ? queue : [...queue, next];
}

/** Remove the prompt for `keyPath`, regardless of whether it was unlocked or dismissed. */
export function resolveUnlock(keyPath: string): void {
  unlockQueue.update((queue) => queue.filter((p) => p.keyPath !== keyPath));
}
