import { derived, writable } from 'svelte/store';
import type { PasswordNeeded } from '#lib/backend/contract.ts';
import { shownHost } from '#lib/shared/privacy.ts';

// Logins that are waiting for a password, oldest first. The dialog displays the first one; every
// request is a connection of its own, so none gets merged into another.
export const loginQueue = writable<PasswordNeeded[]>([]);

export const loginPrompt = derived(loginQueue, (queue) => queue[0] ?? null);

/** Removes the prompt `requestId`: it was answered, cancelled, or is no longer being waited on. */
export function resolveLogin(requestId: number): void {
  loginQueue.update((queue) => queue.filter((p) => p.requestId !== requestId));
}

/** `user@host` the way the dialog displays it: with the host masked in streamer mode. */
export function loginLabel(login: string, streamerOn: boolean): string {
  const at = login.lastIndexOf('@');
  return `${login.slice(0, at + 1)}${shownHost(login.slice(at + 1), streamerOn)}`;
}
