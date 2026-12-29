import { writable } from 'svelte/store';
import type { FoundServicePayload } from '#lib/backend/contract.ts';

// Result of discovery for each host: a host holds either a set of detected
// services or a discovery failure. The dashboard displays the services or a hint.
export type DetectedServices =
  { kind: 'detected'; services: FoundServicePayload[] } | { kind: 'failed'; message: string };

/** Most recent discovery result for each host, indexed by host name. */
export const serviceMap = writable<Map<string, DetectedServices>>(new Map());
