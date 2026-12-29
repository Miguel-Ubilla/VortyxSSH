import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import type { HostPayload } from '#lib/backend/contract.ts';
import { inventory } from '#lib/features/fleet/inventory.ts';
import { linkStates } from '#lib/features/fleet/linkStates.ts';
import { samples } from '#lib/features/fleet/samples.ts';
import { serviceMap } from '#lib/features/fleet/detected.ts';
import { tunnelStates } from '#lib/features/fleet/tunnelStates.ts';
import { recipeRun, startRecipeRun, resetRecipeRun } from '#lib/features/recipes/recipes.ts';
import { tabs } from '#lib/app/tabs.ts';
import { faultBanner } from '#lib/app/faults.ts';
import { keyInstall, clearInstall, startInstall } from '#lib/features/provision/keyInstall.ts';
import { unlockPrompt, unlockQueue } from '#lib/features/auth/unlock.ts';
import {
  onFault,
  onLinkState,
  onInventoryLoaded,
  onPassphraseNeeded,
  onProvisionFinished,
  onProvisionFailed,
  onProvisionProgress,
  onProvisionRolledBack,
  onSample,
  onServicesFound,
  onServiceScanFailed,
  onRecipeOutcome,
  onShellEnded,
  onTunnelState,
  hasShellEnded
} from '#lib/backend/dispatch.ts';

describe('ipc event router', () => {
  beforeEach(() => {
    inventory.set([]);
    linkStates.set(new Map());
    samples.set(new Map());
    serviceMap.set(new Map());
    tunnelStates.set(new Map());
    faultBanner.set(null);
    unlockQueue.set([]);
  });

  it('routes a inventory-loaded payload into the hosts store', () => {
    const payload: HostPayload[] = [
      {
        name: 'web-1',
        hostname: '10.0.0.1',
        user: 'root',
        port: 22,
        tags: [],
        source: 'manual',
        hasKey: false,
        monitoring: 'ssh',
        localForwards: [],
        tunnelAutostart: false,
        forwardAgent: false
      }
    ];

    onInventoryLoaded(payload);

    expect(get(inventory)).toEqual(payload);
  });

  it('routes a link-state-changed payload into the statuses store', () => {
    onLinkState({ hostName: 'web-1', status: { kind: 'connected' } });
    onLinkState({ hostName: 'web-2', status: { kind: 'failed', message: 'down' } });

    const map = get(linkStates);
    expect(map.get('web-1')).toEqual({ kind: 'connected' });
    expect(map.get('web-2')).toEqual({ kind: 'failed', message: 'down' });
  });

  it('replaces a host status on the next change', () => {
    onLinkState({ hostName: 'web-1', status: { kind: 'connecting' } });
    onLinkState({ hostName: 'web-1', status: { kind: 'connected' } });

    expect(get(linkStates).get('web-1')).toEqual({ kind: 'connected' });
    expect(get(linkStates).size).toBe(1);
  });

  it('routes a sample-arrived payload into the metrics store', () => {
    onSample({
      hostName: 'web-1',
      metrics: { cpuPercent: 12.5, topProcesses: [], ageSeconds: 0 }
    });

    expect(get(samples).get('web-1')?.cpuPercent).toBe(12.5);
  });

  it('merges a partial metrics update, preserving prior fields', () => {
    // A full snapshot is sent by the poller...
    onSample({
      hostName: 'web-1',
      metrics: {
        cpuPercent: 90,
        ramPercent: 10,
        diskPercent: 5,
        topProcesses: [{ name: 'pg', cpuPercent: 50, memPercent: 20 }],
        ageSeconds: 0
      }
    });
    // ...and afterwards discovery sends a partial holding only os-info (cpu/ram/disk absent).
    onSample({
      hostName: 'web-1',
      metrics: { osInfo: 'Ubuntu 22.04', topProcesses: [], ageSeconds: 0 }
    });

    const m = get(samples).get('web-1');
    expect(m?.cpuPercent).toBe(90); // not erased — this keeps the alert count stable
    expect(m?.ramPercent).toBe(10);
    expect(m?.osInfo).toBe('Ubuntu 22.04');
    expect(m?.topProcesses).toHaveLength(1);
  });

  it('prunes status/metrics/services for hosts dropped on reload', () => {
    onLinkState({ hostName: 'web-1', status: { kind: 'connected' } });
    onLinkState({ hostName: 'web-2', status: { kind: 'connected' } });
    onSample({ hostName: 'web-2', metrics: { cpuPercent: 90, topProcesses: [], ageSeconds: 0 } });
    onServicesFound({ hostName: 'web-2', services: [{ kind: 'docker', metrics: [] }] });

    onInventoryLoaded([
      {
        name: 'web-1',
        hostname: '10.0.0.1',
        user: 'root',
        port: 22,
        tags: [],
        source: 'manual',
        hasKey: false,
        monitoring: 'ssh',
        localForwards: [],
        tunnelAutostart: false,
        forwardAgent: false
      }
    ]);

    expect(get(linkStates).has('web-2')).toBe(false);
    expect(get(samples).has('web-2')).toBe(false);
    expect(get(serviceMap).has('web-2')).toBe(false);
    expect(get(linkStates).get('web-1')).toEqual({ kind: 'connected' });
  });

  it('routes a services-found payload into the services store', () => {
    onServicesFound({
      hostName: 'web-1',
      services: [{ kind: 'docker', metrics: [{ name: 'containers_running', value: 4 }] }]
    });

    expect(get(serviceMap).get('web-1')).toEqual({
      kind: 'detected',
      services: [{ kind: 'docker', metrics: [{ name: 'containers_running', value: 4 }] }]
    });
  });

  it('routes a service-scan-failed payload, replacing a prior detection', () => {
    onServicesFound({ hostName: 'web-1', services: [{ kind: 'nginx', metrics: [] }] });
    onServiceScanFailed({ hostName: 'web-1', message: 'scan timed out' });

    expect(get(serviceMap).get('web-1')).toEqual({ kind: 'failed', message: 'scan timed out' });
    expect(get(serviceMap).size).toBe(1);
  });

  it('routes an error payload into the notifications store', () => {
    onFault('boom');

    expect(get(faultBanner)).toBe('boom');
  });

  it('routes a recipe-outcome into the active run, keyed by host', () => {
    startRecipeRun('deploy', ['web-1', 'web-2']);
    onRecipeOutcome({ hostName: 'web-2', snippetName: 'deploy', ok: true, output: 'done' });

    const run = get(recipeRun);
    expect(run?.entries[0].pending).toBe(true); // web-1 is left untouched
    expect(run?.entries[1]).toEqual({ hostName: 'web-2', pending: false, ok: true, output: 'done' });
    resetRecipeRun();
  });

  it('shell-ended without output closes the tab matched by backend id', () => {
    const tab = tabs.spawn('terminal', 'web-1');
    tabs.setTermId(tab.id, 501);

    onShellEnded(501, false);

    expect(get(tabs).some((s) => s.id === tab.id)).toBe(false);
  });

  it('shell-ended after output keeps the tab, marked closed', () => {
    const tab = tabs.spawn('terminal', 'web-1');
    const other = tabs.spawn('terminal', 'db-1');
    tabs.setTermId(tab.id, 502);
    tabs.setTermId(other.id, 503);
    tabs.setStatus(tab.id, 'connected');
    tabs.setStatus(other.id, 'connected');

    onShellEnded(502, true);

    const list = get(tabs);
    expect(list.find((s) => s.id === tab.id)?.status).toBe('closed');
    expect(list.find((s) => s.id === other.id)?.status).toBe('connected');
    tabs.close(tab.id);
    tabs.close(other.id);
  });

  it('a shell-ended that races ahead of shellAttach reconciles on setTermId', () => {
    // The exit fires before any tab has recorded termId 777, so it is held together with
    // its hadOutput...
    onShellEnded(777, false);
    onShellEnded(778, true);
    // ...and then the tab records its id and finds out how it exited (consumed once).
    expect(hasShellEnded(777)).toBe(false);
    expect(hasShellEnded(777)).toBeUndefined();
    expect(hasShellEnded(778)).toBe(true);
    expect(hasShellEnded(778)).toBeUndefined();
    // Nothing is held for a session that is still running.
    expect(hasShellEnded(779)).toBeUndefined();
  });

  it('routes key-setup progress into the active run, then a terminal outcome', () => {
    startInstall('web-1');
    onProvisionProgress({
      hostName: 'web-1',
      step: { index: 3, total: 6, description: 'Verifying key authentication' }
    });
    expect(get(keyInstall)).toEqual({
      hostName: 'web-1',
      phase: { kind: 'running', step: { index: 3, total: 6, description: 'Verifying key authentication' } }
    });

    onProvisionFinished({ hostName: 'web-1', keyPath: '/k/id_ed25519', passwordOff: false });
    expect(get(keyInstall)).toEqual({
      hostName: 'web-1',
      phase: { kind: 'complete', keyPath: '/k/id_ed25519', passwordOff: false }
    });

    // A step that is still queued after the outcome must not bring back the running view.
    onProvisionProgress({
      hostName: 'web-1',
      step: { index: 6, total: 6, description: 'Final verification' }
    });
    expect(get(keyInstall)?.phase.kind).toBe('complete');
    clearInstall();
  });

  it('a key-setup failure/rollback shows for its host even with no open run', () => {
    clearInstall(); // no run is open
    onProvisionFailed({ hostName: 'db-1', error: 'Connection failed', passwordMayBeOff: false });
    expect(get(keyInstall)).toEqual({
      hostName: 'db-1',
      phase: { kind: 'failed', error: 'Connection failed', passwordMayBeOff: false }
    });

    onProvisionRolledBack({ hostName: 'db-1', result: 'Restored.' });
    expect(get(keyInstall)).toEqual({ hostName: 'db-1', phase: { kind: 'rolledBack', result: 'Restored.' } });
    clearInstall();
  });

  it('queues passphrase-needed prompts, one per key', () => {
    onPassphraseNeeded({ hostName: 'web-1', keyPath: '/home/me/.ssh/id_ed25519' });
    onPassphraseNeeded({ hostName: 'db-1', keyPath: '/home/me/.ssh/other' });
    onPassphraseNeeded({ hostName: 'web-2', keyPath: '/home/me/.ssh/id_ed25519' });

    expect(get(unlockPrompt)).toEqual({ hostName: 'web-1', keyPath: '/home/me/.ssh/id_ed25519' });
    expect(get(unlockQueue).map((p) => p.keyPath)).toEqual([
      '/home/me/.ssh/id_ed25519',
      '/home/me/.ssh/other'
    ]);
  });

  it("keeps each host's latest tunnel status and forgets a stopped one", () => {
    onTunnelState({ hostName: 'nas', status: { kind: 'connecting' } });
    onTunnelState({ hostName: 'nas', status: { kind: 'up' } });
    onTunnelState({ hostName: 'db', status: { kind: 'retrying', message: 'connection lost' } });
    expect(get(tunnelStates).get('nas')).toEqual({ kind: 'up' });
    expect(get(tunnelStates).get('db')).toEqual({ kind: 'retrying', message: 'connection lost' });

    onTunnelState({ hostName: 'nas', status: { kind: 'stopped' } });
    expect(get(tunnelStates).has('nas')).toBe(false);
  });

  it('drops the tunnel status of a host that is gone', () => {
    onTunnelState({ hostName: 'old', status: { kind: 'failed', message: 'x' } });
    onInventoryLoaded([]);
    expect(get(tunnelStates).has('old')).toBe(false);
  });
});
