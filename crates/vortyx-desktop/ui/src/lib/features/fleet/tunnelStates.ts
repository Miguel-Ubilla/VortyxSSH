import { writable } from 'svelte/store';
import type { ForwardStatePayload } from '#lib/backend/contract.ts';

/** Most recent tunnel status for each host, keyed by host name; when a host has no
 *  entry, no tunnel is running for it. */
export const tunnelStates = writable<Map<string, ForwardStatePayload>>(new Map());
