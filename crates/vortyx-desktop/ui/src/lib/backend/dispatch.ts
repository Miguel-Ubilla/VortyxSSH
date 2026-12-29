// Side-effect-free routing from events to stores. It stays clear of the Tauri runtime
// so it can be unit-tested; `subscribe.ts` connects these to the generated events.

import { get } from 'svelte/store';
import type {
  LinkStatePayload,
  FilePeek,
  HostPayload,
  PassphraseNeeded,
  ProvisionFinished,
  ProvisionFailed,
  ProvisionProgressed,
  ProvisionRolledBack,
  HostSamplePayload,
  PasswordNeeded,
  FoundServicePayload,
  FilesConnected,
  FilesListed,
  FilesDisconnected,
  FilesOpFinished,
  RecipeOutcome,
  TransferTickPayload,
  ForwardStateChanged
} from '#lib/backend/contract.ts';
import { inventory } from '#lib/features/fleet/inventory.ts';
import { linkStates } from '#lib/features/fleet/linkStates.ts';
import { samples, mergeSamples } from '#lib/features/fleet/samples.ts';
import { serviceMap } from '#lib/features/fleet/detected.ts';
import { tunnelStates } from '#lib/features/fleet/tunnelStates.ts';
import { markChecked } from '#lib/features/fleet/freshness.ts';
import { recipeRun, foldRunResult } from '#lib/features/recipes/recipes.ts';
import { tabs } from '#lib/app/tabs.ts';
import { filesStore } from '#lib/features/files/filesStore.ts';
import { closeSessionTab } from '#lib/app/tabNav.ts';
import { faultBanner } from '#lib/app/faults.ts';
import {
  keyInstall,
  foldFinished,
  foldFailed,
  foldProgress,
  foldRollback
} from '#lib/features/provision/keyInstall.ts';
import { requestUnlock, unlockQueue } from '#lib/features/auth/unlock.ts';
import { loginQueue } from '#lib/features/auth/login.ts';
import { announceRelease } from '#lib/app/release.ts';
import type { ReleaseAvailable } from '#lib/backend/contract.ts';

export function onInventoryLoaded(payload: HostPayload[]): void {
  inventory.set(payload);
  // Discard status/metrics belonging to hosts that no longer exist, so a name that a
  // new host reuses never picks up the stale sample of the old host.
  const names = new Set(payload.map((h) => h.name));
  const prune = <V>(m: Map<string, V>) => new Map([...m].filter(([name]) => names.has(name)));
  linkStates.update(prune);
  samples.update(prune);
  serviceMap.update(prune);
  tunnelStates.update(prune);
}

export function onLinkState(payload: { hostName: string; status: LinkStatePayload }): void {
  markChecked();
  linkStates.update((m) => new Map(m).set(payload.hostName, payload.status));
}

export function onSample(payload: { hostName: string; metrics: HostSamplePayload }): void {
  markChecked();
  samples.update((m) =>
    new Map(m).set(payload.hostName, mergeSamples(m.get(payload.hostName), payload.metrics))
  );
}

export function onServicesFound(payload: { hostName: string; services: FoundServicePayload[] }): void {
  serviceMap.update((m) =>
    new Map(m).set(payload.hostName, { kind: 'detected', services: payload.services })
  );
}

export function onServiceScanFailed(payload: { hostName: string; message: string }): void {
  serviceMap.update((m) => new Map(m).set(payload.hostName, { kind: 'failed', message: payload.message }));
}

// No entry remains for a stopped tunnel, so a host renamed or deleted while its
// tunnel is winding down does not retain a stale one.
export function onTunnelState(payload: ForwardStateChanged): void {
  tunnelStates.update((m) => {
    const next = new Map(m);
    if (payload.status.kind === 'stopped') next.delete(payload.hostName);
    else next.set(payload.hostName, payload.status);
    return next;
  });
}

export function onRecipeOutcome(payload: RecipeOutcome): void {
  recipeRun.update((run) => foldRunResult(run, payload));
}

// The remote shell of a terminal exited, or its connection dropped. The
// backend has already torn its session down. A tab that displayed output remains,
// flagged as closed, so the server's last words can still be read; one that never did
// (a failed connect, with its reason in the status bar) is removed. A close started by
// the user never emits this, hence no double teardown occurs.
//
// A connect that fails instantly can emit shell-ended before shellAttach resolves, so
// the tab lacks a termId at that point: the id is parked and the tab reconciles once it
// records its backend id (`terminalDidExit`), instead of leaving a dead tab open.
const earlyExits = new Map<number, boolean>();

export function onShellEnded(sessionId: number, hadOutput: boolean): void {
  const target = get(tabs).find((s) => s.termId === sessionId);
  if (!target) earlyExits.set(sessionId, hadOutput);
  else if (hadOutput) tabs.setStatus(target.id, 'closed');
  else closeSessionTab(target.id);
}

/** Tells whether backend session `termId` exited before its tab had recorded it (the
 *  fast-fail race): gives its `hadOutput`, or `undefined` if it did not. It consumes the
 *  pending entry; call it immediately after a tab sets termId. */
export function hasShellEnded(termId: number): boolean | undefined {
  const hadOutput = earlyExits.get(termId);
  earlyExits.delete(termId);
  return hadOutput;
}

// SFTP events (/). Each one carries the backend session id that the sftp
// store uses as its key, so the stamping done by the per-session forwarder sends it to
// the correct tab without guessing from paths. `SftpView` reflects the store status in the sidebar.
export function onFilesConnected(payload: FilesConnected): void {
  filesStore.setStatus(payload.sessionId, 'connected');
}

export function onFilesListed(payload: FilesListed): void {
  filesStore.listing(payload.sessionId, 'remote', payload.path, payload.entries);
}

export function onFilesOpFinished(payload: FilesOpFinished): void {
  filesStore.opDone(payload.sessionId, payload.ok, payload.error ?? undefined);
}

// The core emits `files-disconnected` after a listing error rather than a hard teardown;
// the reason is shown but the tab stays — closing it is up to the user.
export function onFilesDisconnected(payload: FilesDisconnected): void {
  filesStore.sessionError(payload.sessionId, payload.reason);
}

export function onFilePeek(payload: FilePeek): void {
  filesStore.setPreview(payload.sessionId, { path: payload.path, content: payload.content });
}

export function onTransferTick(payload: TransferTickPayload): void {
  filesStore.progress(payload.sessionId, payload);
}

// Automatic key-setup events (/). Progress moves forward only the run of the active
// host; a final outcome is always shown for its host. The card refresh upon
// completion is triggered by the progress panel component (an ipc call), so this remains
// a store update with no side effects.
export function onProvisionProgress(payload: ProvisionProgressed): void {
  keyInstall.update((run) => foldProgress(run, payload.hostName, payload.step));
}

export function onProvisionFinished(payload: ProvisionFinished): void {
  keyInstall.set(foldFinished(payload.hostName, payload.keyPath, payload.passwordOff));
}

export function onProvisionFailed(payload: ProvisionFailed): void {
  keyInstall.set(foldFailed(payload.hostName, payload.error, payload.passwordMayBeOff));
}

export function onProvisionRolledBack(payload: ProvisionRolledBack): void {
  keyInstall.set(foldRollback(payload.hostName, payload.result));
}

// A newer release spotted by the startup check → the update banner.
export function onReleaseAvailable(payload: ReleaseAvailable): void {
  announceRelease(payload.info);
}

export function onFault(message: string): void {
  faultBanner.set(message);
}

// An encrypted key that the core was unable to use. It is queued per key, so
// the hosts that share it wait on a single dialog.
export function onPassphraseNeeded(payload: PassphraseNeeded): void {
  unlockQueue.update((queue) => requestUnlock(queue, payload));
}

// A login that is waiting on its password; `submit_password` answers it.
export function onPasswordNeeded(payload: PasswordNeeded): void {
  loginQueue.update((queue) => [...queue, payload]);
}
