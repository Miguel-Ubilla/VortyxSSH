// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';
import type { CloseRequestedEvent, Window } from '@tauri-apps/api/window';
import type { ForwardStatePayload } from '#lib/backend/contract.ts';
import type { Tab } from '#lib/app/tabs.ts';
import { blankFilesSession, type FilesSession } from '#lib/features/files/filesStore.ts';
import { tunnelStates } from '#lib/features/fleet/tunnelStates.ts';
import { startRecipeRun, resetRecipeRun, recipeRun } from '#lib/features/recipes/recipes.ts';
import {
  tallyActiveWork,
  summarizeActiveWork,
  onWindowCloseRequested,
  quitDialog,
  type ActiveWork
} from '#lib/app/exitGuard.ts';

const NONE: ActiveWork = { terminals: 0, transfers: 0, tunnels: 0, snippetRuns: 0 };

const terminal = (status: Tab['status']): Tab => ({
  id: Math.random(),
  kind: 'terminal',
  hostName: 'web-1',
  status
});

describe('countLiveWork', () => {
  it('counts only what a quit would cut off', () => {
    const list = [
      terminal('connecting'),
      terminal('connected'),
      // A tab that has ended amounts to just its last screen; one that failed never got connected.
      terminal('closed'),
      terminal('failed'),
      { ...terminal('connected'), kind: 'sftp' } as Tab
    ];
    const idle = blankFilesSession('web-1');
    const running: FilesSession = {
      ...blankFilesSession('db-1'),
      transfer: { kind: 'download', name: 'a.log', done: 1, total: 2 }
    };
    // Waiting behind a mkdir: it has not started, yet it would still be lost.
    const queued: FilesSession = {
      ...blankFilesSession('db-2'),
      pending: [
        { kind: 'mkdir', refresh: 'remote' },
        { kind: 'upload', name: 'b.txt', refresh: 'remote' }
      ]
    };
    const busyOnly: FilesSession = {
      ...blankFilesSession('db-3'),
      pending: [{ kind: 'delete', refresh: 'remote' }]
    };
    const tunnels = new Map<string, ForwardStatePayload>([
      ['a', { kind: 'connecting' }],
      ['b', { kind: 'up' }],
      ['c', { kind: 'retrying', message: 'refused' }],
      ['d', { kind: 'failed', message: 'gone' }]
    ]);
    const run = {
      snippetName: 'deploy',
      entries: [
        { hostName: 'a', pending: false, ok: true, output: '' },
        { hostName: 'b', pending: true, ok: false, output: '' }
      ]
    };

    expect(
      tallyActiveWork(
        list,
        new Map([
          [1, idle],
          [2, running],
          [3, queued],
          [4, busyOnly]
        ]),
        tunnels,
        run
      )
    ).toEqual({ terminals: 2, transfers: 2, tunnels: 3, snippetRuns: 1 });
  });

  it('finds nothing live in an idle app or a finished snippet run', () => {
    const done = { snippetName: 'x', entries: [{ hostName: 'a', pending: false, ok: true, output: '' }] };
    expect(tallyActiveWork([], new Map(), new Map(), null)).toEqual(NONE);
    expect(tallyActiveWork([], new Map(), new Map(), done)).toEqual(NONE);
  });

  it('still counts a snippet run whose results panel was closed', () => {
    startRecipeRun('deploy', ['a']);
    resetRecipeRun();
    expect(tallyActiveWork([], new Map(), new Map(), get(recipeRun)).snippetRuns).toBe(1);
    recipeRun.set(null);
  });
});

describe('handleCloseRequested', () => {
  const order: string[] = [];
  const event = { preventDefault: vi.fn(() => order.push('preventDefault')) };
  const win = {
    isVisible: vi.fn(async () => true),
    unminimize: vi.fn(async () => void order.push('unminimize')),
    setFocus: vi.fn(async () => void order.push('setFocus'))
  };
  const close = () =>
    onWindowCloseRequested(event as unknown as CloseRequestedEvent, win as unknown as Window);

  beforeEach(() => {
    order.length = 0;
    vi.clearAllMocks();
    win.isVisible.mockResolvedValue(true);
    quitDialog.set(null);
    tunnelStates.set(new Map());
  });

  it('asks in a window brought out of the taskbar or dock, after holding the close', async () => {
    tunnelStates.set(new Map([['web-1', { kind: 'up' }]]));
    await close();
    expect(get(quitDialog)).toBe('1 tunnel');
    expect(order).toEqual(['preventDefault', 'unminimize', 'setFocus']);
  });

  it('lets the window close when nothing is live', async () => {
    await close();
    expect(order).toEqual([]);
    expect(get(quitDialog)).toBeNull();
  });

  it('keeps a window the tray hid, without asking or showing it', async () => {
    tunnelStates.set(new Map([['web-1', { kind: 'up' }]]));
    win.isVisible.mockResolvedValue(false);
    await close();
    expect(order).toEqual(['preventDefault']);
    expect(get(quitDialog)).toBeNull();
  });
});

describe('describeLiveWork', () => {
  it('lists the counts, singular or plural, with "and" before the last', () => {
    expect(summarizeActiveWork({ terminals: 2, transfers: 1, tunnels: 1, snippetRuns: 0 })).toBe(
      '2 terminals, 1 transfer and 1 tunnel'
    );
    expect(summarizeActiveWork({ ...NONE, terminals: 1 })).toBe('1 terminal');
    expect(summarizeActiveWork({ ...NONE, tunnels: 3, snippetRuns: 1 })).toBe('3 tunnels and 1 snippet run');
    expect(summarizeActiveWork({ terminals: 1, transfers: 2, tunnels: 2, snippetRuns: 1 })).toBe(
      '1 terminal, 2 transfers, 2 tunnels and 1 snippet run'
    );
  });

  it('is empty when nothing is live', () => {
    expect(summarizeActiveWork(NONE)).toBe('');
  });
});

// Stored like the remaining UI prefs: a fake Tauri store and a new module for every test.
const backend = { get: vi.fn(), set: vi.fn(), save: vi.fn() };
vi.mock('@tauri-apps/plugin-store', () => ({ load: vi.fn(async () => backend) }));

async function fresh() {
  vi.resetModules();
  return (await import('#lib/app/exitGuard.ts')).quitGuard;
}

describe('confirmQuit persistence', () => {
  beforeEach(() => {
    localStorage.clear();
    backend.get.mockReset();
    backend.set.mockReset().mockResolvedValue(undefined);
    backend.save.mockReset().mockResolvedValue(undefined);
  });

  it('defaults to asking and reads the localStorage mirror', async () => {
    expect(get(await fresh())).toBe(true);
    localStorage.setItem('vtx-confirm-quit', 'false');
    expect(get(await fresh())).toBe(false);
  });

  it('has the store written by the time set resolves, as a quit follows at once', async () => {
    const confirmQuit = await fresh();
    await confirmQuit.set(false);
    expect(backend.set).toHaveBeenCalledWith('confirmQuit', false);
    expect(backend.save).toHaveBeenCalled();
    expect(localStorage.getItem('vtx-confirm-quit')).toBe('false');
  });

  it('hydrate applies the stored value without clobbering a fresh user flip', async () => {
    backend.get.mockResolvedValue(false);
    const confirmQuit = await fresh();
    void confirmQuit.set(true);
    await confirmQuit.hydrate();
    expect(get(confirmQuit)).toBe(true);
  });
});
