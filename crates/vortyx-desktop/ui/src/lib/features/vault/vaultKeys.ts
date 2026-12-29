import { writable } from 'svelte/store';
import type { StoredKeyPayload } from '#lib/backend/contract.ts';
import { getVaultKeys } from '#lib/backend/gateway.ts';

export const vaultKeys = writable<StoredKeyPayload[]>([]);

export async function reloadVaultKeys(): Promise<void> {
  vaultKeys.set(await getVaultKeys());
}
