import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

type Listener = (e: { payload: unknown }) => void;

// Grab the callback that each event is attached to, swapping out the Tauri-backed
// bindings so that the event-name -> handler mapping can be tested outside the runtime.
const { listeners } = vi.hoisted(() => ({ listeners: {} as Record<string, Listener> }));

vi.mock('#lib/backend/contract.ts', () => {
  const channel = (name: string) => ({
    listen: (cb: Listener) => {
      listeners[name] = cb;
      return Promise.resolve(() => delete listeners[name]);
    }
  });
  return {
    events: {
      inventoryLoaded: channel('inventoryLoaded'),
      linkStateChanged: channel('linkStateChanged'),
      sampleArrived: channel('sampleArrived'),
      servicesFound: channel('servicesFound'),
      serviceScanFailed: channel('serviceScanFailed'),
      forwardStateChanged: channel('forwardStateChanged'),
      recipeOutcome: channel('recipeOutcome'),
      shellEnded: channel('shellEnded'),
      filesConnected: channel('filesConnected'),
      filesListed: channel('filesListed'),
      filesOpFinished: channel('filesOpFinished'),
      filesDisconnected: channel('filesDisconnected'),
      filePeek: channel('filePeek'),
      transferTick: channel('transferTick'),
      provisionProgressed: channel('provisionProgressed'),
      provisionFinished: channel('provisionFinished'),
      provisionFailed: channel('provisionFailed'),
      provisionRolledBack: channel('provisionRolledBack'),
      releaseAvailable: channel('releaseAvailable'),
      passphraseNeeded: channel('passphraseNeeded'),
      passwordNeeded: channel('passwordNeeded'),
      faultRaised: channel('faultRaised')
    }
  };
});

import { inventory } from '#lib/features/fleet/inventory.ts';
import { linkStates } from '#lib/features/fleet/linkStates.ts';
import { samples } from '#lib/features/fleet/samples.ts';
import { serviceMap } from '#lib/features/fleet/detected.ts';
import { recipeRun, startRecipeRun, resetRecipeRun } from '#lib/features/recipes/recipes.ts';
import { tabs } from '#lib/app/tabs.ts';
import { filesStore } from '#lib/features/files/filesStore.ts';
import { faultBanner } from '#lib/app/faults.ts';
import { unlockPrompt, unlockQueue } from '#lib/features/auth/unlock.ts';
import { loginPrompt, loginQueue } from '#lib/features/auth/login.ts';
import { wireBackendEvents } from '#lib/backend/wire.ts';

describe('startEventBridge', () => {
  beforeEach(() => {
    inventory.set([]);
    linkStates.set(new Map());
    samples.set(new Map());
    serviceMap.set(new Map());
    faultBanner.set(null);
    unlockQueue.set([]);
    loginQueue.set([]);
    resetRecipeRun();
  });

  it('routes each event to its matching store', async () => {
    await wireBackendEvents();

    listeners.inventoryLoaded({
      payload: [
        {
          name: 'web-1',
          hostname: '10.0.0.1',
          user: 'root',
          port: 22,
          tags: [],
          source: 'manual',
          hasKey: false
        }
      ]
    });
    listeners.linkStateChanged({ payload: { hostName: 'web-1', status: { kind: 'connected' } } });
    listeners.sampleArrived({
      payload: { hostName: 'web-1', metrics: { cpuPercent: 5, topProcesses: [], ageSeconds: 0 } }
    });
    listeners.servicesFound({
      payload: { hostName: 'web-1', services: [{ kind: 'redis', metrics: [] }] }
    });
    startRecipeRun('deploy', ['web-1']);
    listeners.recipeOutcome({
      payload: { hostName: 'web-1', snippetName: 'deploy', ok: true, output: 'done' }
    });
    listeners.faultRaised({ payload: { message: 'nope' } });
    listeners.passphraseNeeded({ payload: { hostName: 'web-1', keyPath: '/k/id_ed25519' } });

    expect(get(inventory)).toHaveLength(1);
    expect(get(linkStates).get('web-1')).toEqual({ kind: 'connected' });
    expect(get(samples).get('web-1')?.cpuPercent).toBe(5);
    expect(get(serviceMap).get('web-1')).toEqual({
      kind: 'detected',
      services: [{ kind: 'redis', metrics: [] }]
    });
    expect(get(recipeRun)?.entries[0]).toEqual({
      hostName: 'web-1',
      pending: false,
      ok: true,
      output: 'done'
    });
    expect(get(faultBanner)).toBe('nope');
    expect(get(unlockPrompt)).toEqual({ hostName: 'web-1', keyPath: '/k/id_ed25519' });
  });

  it('queues password prompts in order', async () => {
    await wireBackendEvents();
    const first = { requestId: 7, hostName: 'nas', login: 'admin@10.0.0.5', retry: false, newHostKey: null };
    const second = { ...first, requestId: 8, hostName: 'db' };
    listeners.passwordNeeded({ payload: first });
    listeners.passwordNeeded({ payload: second });
    expect(get(loginPrompt)).toEqual(first);
    expect(get(loginQueue)).toEqual([first, second]);
  });

  it('shell-ended closes the tab whose backend id matches', async () => {
    await wireBackendEvents();
    const tab = tabs.spawn('terminal', 'web-1');
    tabs.setTermId(tab.id, 42); // the public backend id that the event brings

    listeners.shellEnded({ payload: { sessionId: 42, hadOutput: false } });

    expect(get(tabs).some((s) => s.id === tab.id)).toBe(false);
  });

  it('shell-ended passes hadOutput on: a tab that showed output stays, closed', async () => {
    await wireBackendEvents();
    const tab = tabs.spawn('terminal', 'web-1');
    tabs.setTermId(tab.id, 43);

    listeners.shellEnded({ payload: { sessionId: 43, hadOutput: true } });

    expect(get(tabs).find((s) => s.id === tab.id)?.status).toBe('closed');
    tabs.close(tab.id);
  });

  it('routes sftp events into the matching session by its backend id', async () => {
    await wireBackendEvents();
    // Two SFTP tabs running at once; a listing meant for one must not spill into the other.
    filesStore.open(11, 'web-1');
    filesStore.open(22, 'db-1');

    listeners.filesConnected({ payload: { sessionId: 11, hostName: 'web-1' } });
    listeners.filesListed({
      payload: {
        sessionId: 11,
        path: '/srv',
        entries: [{ name: 'app.log', path: '/srv/app.log', size: 12, isDir: false, modified: null }]
      }
    });

    const tab11 = get(filesStore).get(11);
    const tab22 = get(filesStore).get(22);
    expect(tab11?.status).toBe('connected');
    expect(tab11?.remote.path).toBe('/srv');
    expect(tab11?.remote.entries).toHaveLength(1);
    // The remaining tab is left unchanged — the stamped session id keeps the two separate.
    expect(tab22?.status).toBe('connecting');
    expect(tab22?.remote.entries).toHaveLength(0);

    filesStore.remove(11);
    filesStore.remove(22);
  });
});
