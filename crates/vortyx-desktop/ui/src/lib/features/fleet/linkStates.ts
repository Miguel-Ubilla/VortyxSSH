import { writable } from 'svelte/store';
import type { LinkStatePayload } from '#lib/backend/contract.ts';

/** Live connection status for each host, keyed by host name. */
export const linkStates = writable<Map<string, LinkStatePayload>>(new Map());
