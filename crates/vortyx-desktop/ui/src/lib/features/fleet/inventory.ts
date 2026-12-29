import { writable } from 'svelte/store';
import type { HostPayload } from '#lib/backend/contract.ts';

/** The known hosts, kept up to date by the `inventory-loaded` event. */
export const inventory = writable<HostPayload[]>([]);

/** The first host of every name. The backend opens a name on its first host, so a later
 *  namesake cannot be reached by name and a picker lists it only once. */
export function uniqueByName(list: HostPayload[]): HostPayload[] {
  const seen = new Set<string>();
  return list.filter((h) => {
    if (seen.has(h.name)) return false;
    seen.add(h.name);
    return true;
  });
}
