// One bootstrap step that subscribes each backend event into the stores.
// It returns a disposer that drops every listener; should any listen call
// fail, the listeners already registered are disposed so that none leak.

import type { UnlistenFn } from '@tauri-apps/api/event';
import { events } from '#lib/backend/contract.ts';
import {
  onFault,
  onFilePeek,
  onLinkState,
  onInventoryLoaded,
  onProvisionFinished,
  onProvisionFailed,
  onProvisionProgress,
  onProvisionRolledBack,
  onSample,
  onServicesFound,
  onServiceScanFailed,
  onReleaseAvailable,
  onFilesConnected,
  onFilesListed,
  onFilesDisconnected,
  onFilesOpFinished,
  onRecipeOutcome,
  onShellEnded,
  onTransferTick,
  onTunnelState,
  onPassphraseNeeded,
  onPasswordNeeded
} from '#lib/backend/dispatch.ts';

export async function wireBackendEvents(): Promise<() => void> {
  const offs: UnlistenFn[] = [];
  try {
    offs.push(await events.inventoryLoaded.listen((e) => onInventoryLoaded(e.payload)));
    offs.push(await events.linkStateChanged.listen((e) => onLinkState(e.payload)));
    offs.push(await events.sampleArrived.listen((e) => onSample(e.payload)));
    offs.push(await events.servicesFound.listen((e) => onServicesFound(e.payload)));
    offs.push(await events.serviceScanFailed.listen((e) => onServiceScanFailed(e.payload)));
    offs.push(await events.forwardStateChanged.listen((e) => onTunnelState(e.payload)));
    offs.push(await events.recipeOutcome.listen((e) => onRecipeOutcome(e.payload)));
    offs.push(await events.shellEnded.listen((e) => onShellEnded(e.payload.sessionId, e.payload.hadOutput)));
    offs.push(await events.filesConnected.listen((e) => onFilesConnected(e.payload)));
    offs.push(await events.filesListed.listen((e) => onFilesListed(e.payload)));
    offs.push(await events.filesOpFinished.listen((e) => onFilesOpFinished(e.payload)));
    offs.push(await events.filesDisconnected.listen((e) => onFilesDisconnected(e.payload)));
    offs.push(await events.filePeek.listen((e) => onFilePeek(e.payload)));
    offs.push(await events.transferTick.listen((e) => onTransferTick(e.payload)));
    offs.push(await events.provisionProgressed.listen((e) => onProvisionProgress(e.payload)));
    offs.push(await events.provisionFinished.listen((e) => onProvisionFinished(e.payload)));
    offs.push(await events.provisionFailed.listen((e) => onProvisionFailed(e.payload)));
    offs.push(await events.provisionRolledBack.listen((e) => onProvisionRolledBack(e.payload)));
    offs.push(await events.releaseAvailable.listen((e) => onReleaseAvailable(e.payload)));
    offs.push(await events.passphraseNeeded.listen((e) => onPassphraseNeeded(e.payload)));
    offs.push(await events.passwordNeeded.listen((e) => onPasswordNeeded(e.payload)));
    offs.push(await events.faultRaised.listen((e) => onFault(e.payload.message)));
  } catch (err) {
    offs.forEach((off) => off());
    throw err;
  }
  return () => offs.forEach((off) => off());
}
