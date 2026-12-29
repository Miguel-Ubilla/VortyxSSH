import { describe, expect, it } from 'vitest';
import { get } from 'svelte/store';
import type { DirItemPayload } from '#lib/backend/contract.ts';
import {
  filesStore,
  blankFilesSession,
  storeListing,
  toggleSelect,
  selectedEntries,
  mergeListing,
  storeProgress,
  storeOpResult,
  transferView,
  humanSize,
  humanDate,
  dragData,
  collisionCount,
  duplicateName,
  rootOfPath,
  leafName,
  isSimpleName,
  ABORTED_MARK,
  type PaneState,
  type FilesSession
} from '#lib/features/files/filesStore.ts';

// Navigation/marking/transfer logic of the dual-pane browser is implemented as pure
// reducers, which makes it testable without a Tauri runtime.

function entry(name: string, isDir = false, size = 0): DirItemPayload {
  return { name, path: `/srv/${name}`, size, isDir, modified: null };
}

function paneWith(entries: DirItemPayload[], marked: string[] = []): PaneState {
  return { path: '/srv', entries, loading: false, marked: new Set(marked) };
}

describe('formatDate', () => {
  it('renders unknown times as an em dash', () => {
    expect(humanDate(null)).toBe('—');
    expect(humanDate(undefined)).toBe('—');
    expect(humanDate(Number.NaN)).toBe('—');
  });

  it('renders a known time with its year, short and long', () => {
    const secs = Date.UTC(2024, 5, 15, 12, 0) / 1000;
    expect(humanDate(secs)).toContain('2024');
    expect(humanDate(secs, true)).toContain('2024');
    expect(humanDate(secs, true).length).toBeGreaterThan(humanDate(secs).length);
  });
});

describe('dragPayload', () => {
  const a = entry('a.txt');
  const b = entry('b.txt');
  const dir = entry('logs', true);
  const parent = { ...entry('..', true), path: '/' };

  it('carries only the dragged file when it is not marked', () => {
    expect(dragData(paneWith([a, b], [b.path]), a)).toEqual([a]);
  });

  it('carries every marked entry, folders included, in listing order', () => {
    const pane = paneWith([a, dir, b], [b.path, dir.path, a.path]);
    expect(dragData(pane, b)).toEqual([a, dir, b]);
    expect(dragData(pane, dir)).toEqual([a, dir, b]);
  });

  it('carries an unmarked folder on its own', () => {
    expect(dragData(paneWith([a, dir], [a.path]), dir)).toEqual([dir]);
  });

  it('carries nothing for the parent row', () => {
    expect(dragData(paneWith([parent]), parent)).toEqual([]);
  });
});

describe('clashCount', () => {
  const listing = [{ ...entry('..', true), path: '/' }, entry('App.log'), entry('www', true)];

  it('counts the names the listing already has, files and folders alike', () => {
    expect(collisionCount(['www', 'App.log', 'new.txt'], listing, false)).toBe(2);
    expect(collisionCount(['new.txt'], listing, false)).toBe(0);
  });

  it('never counts the parent row', () => {
    expect(collisionCount(['..'], listing, false)).toBe(0);
  });

  it('matches across case only where the file system ignores it', () => {
    expect(collisionCount(['app.log', 'WWW'], listing, false)).toBe(0);
    expect(collisionCount(['app.log', 'WWW'], listing, true)).toBe(2);
  });

  it('matches an accented letter composed or not where case is ignored, as macOS does', () => {
    const decomposed = [entry('cafe\u0301.txt')];
    expect(collisionCount(['caf\u00e9.txt'], decomposed, true)).toBe(1);
    expect(collisionCount(['caf\u00e9.txt'], decomposed, false)).toBe(0);
  });
});

describe('repeatedName', () => {
  it('finds two items that would land on one name', () => {
    expect(duplicateName(['readme.txt', 'a.png', 'readme.txt'], false)).toBe('readme.txt');
    expect(duplicateName(['readme.txt', 'a.png'], false)).toBeUndefined();
  });

  it('matches across case only where the file system ignores it', () => {
    expect(duplicateName(['A.txt', 'a.txt'], false)).toBeUndefined();
    expect(duplicateName(['A.txt', 'a.txt'], true)).toBe('a.txt');
  });
});

describe('isPlainName', () => {
  it('takes one plain component and nothing that would land elsewhere', () => {
    for (const name of ['notes.txt', '..hidden', 'a b', 'a\\b']) {
      expect(isSimpleName(name, false)).toBe(true);
    }
    for (const name of ['', '.', '..', 'a/b', './x', 'x/', '.config/autostart']) {
      expect(isSimpleName(name, false)).toBe(false);
    }
  });

  it('splits on a backslash only on Windows', () => {
    expect(isSimpleName('a\\b', true)).toBe(false);
    expect(isSimpleName('..\\x', true)).toBe(false);
    expect(isSimpleName('notes.txt', true)).toBe(true);
  });
});

describe('sftp reducers', () => {
  it('starts a session connecting with both panes empty and loading', () => {
    const s = blankFilesSession('web-1');
    expect(s.status).toBe('connecting');
    expect(s.local.loading).toBe(true);
    expect(s.remote.loading).toBe(true);
    expect(s.local.entries).toEqual([]);
    expect(s.pending).toEqual([]);
  });

  it('applyListing replaces entries at a path and clears marks + loading', () => {
    const pane = paneWith([entry('a')], ['/srv/a']);
    const next = storeListing(pane, '/etc', [entry('b'), entry('c')]);
    expect(next.path).toBe('/etc');
    expect(next.entries.map((e) => e.name)).toEqual(['b', 'c']);
    expect(next.loading).toBe(false);
    // Moving to another directory wipes the marks of the previous one.
    expect(next.marked.size).toBe(0);
  });

  it('toggleMark marks and unmarks, and markedEntries keeps listing order', () => {
    let pane = paneWith([entry('a'), entry('b'), entry('c')]);
    pane = toggleSelect(pane, '/srv/c');
    pane = toggleSelect(pane, '/srv/a');
    expect(selectedEntries(pane).map((e) => e.name)).toEqual(['a', 'c']);
    // Toggling a path that is already marked unmarks it.
    pane = toggleSelect(pane, '/srv/a');
    expect(selectedEntries(pane).map((e) => e.name)).toEqual(['c']);
  });

  it('mergeRefresh widens two different sides to both', () => {
    expect(mergeListing(undefined, 'remote')).toBe('remote');
    expect(mergeListing('remote', 'remote')).toBe('remote');
    expect(mergeListing('local', 'remote')).toBe('both');
    expect(mergeListing('both', 'local')).toBe('both');
  });

  it('applyProgress binds a tick to the front pending transfer op', () => {
    const s: FilesSession = {
      ...blankFilesSession('web-1'),
      pending: [{ kind: 'upload', name: 'a.txt', refresh: 'remote' }]
    };
    const next = storeProgress(s, { sessionId: 1, transferId: 9, done: 50, total: 100 });
    expect(next.transfer).toEqual({ kind: 'upload', name: 'a.txt', done: 50, total: 100 });
  });

  it('applyProgress ignores a tick when the front op is not a transfer', () => {
    const s: FilesSession = {
      ...blankFilesSession('web-1'),
      pending: [{ kind: 'mkdir', refresh: 'remote' }]
    };
    expect(storeProgress(s, { sessionId: 1, transferId: 9, done: 1, total: 2 }).transfer).toBeUndefined();
  });

  it('applyOpDone pops the front op (FIFO), records its refresh, and clears a transfer', () => {
    const s: FilesSession = {
      ...blankFilesSession('web-1'),
      pending: [
        { kind: 'upload', name: 'a', refresh: 'remote' },
        { kind: 'mkdir', refresh: 'remote' }
      ],
      transfer: { kind: 'upload', name: 'a', done: 100, total: 100 }
    };
    const next = storeOpResult(s, true);
    expect(next.pending.map((p) => p.kind)).toEqual(['mkdir']);
    expect(next.refresh).toBe('remote');
    // The op that finished was the transfer, hence its bar gets cleared.
    expect(next.transfer).toBeUndefined();
    expect(next.error).toBeUndefined();
  });

  it('applyOpDone surfaces the error message on failure', () => {
    const s: FilesSession = {
      ...blankFilesSession('web-1'),
      pending: [{ kind: 'delete', name: 'x', refresh: 'remote' }]
    };
    const next = storeOpResult(s, false, 'permission denied');
    expect(next.error).toBe('permission denied');
    expect(next.pending).toEqual([]);
  });

  it('applyOpDone keeps a prior op error on a later success (no mid-batch masking)', () => {
    // In a batch of [delete non-empty folder (fails), delete sibling (ok)], the sibling's
    // success must not conceal the folder's failure — the error stays.
    let s: FilesSession = {
      ...blankFilesSession('web-1'),
      pending: [
        { kind: 'delete', name: 'logs', refresh: 'remote' },
        { kind: 'delete', name: 'notes.txt', refresh: 'remote' }
      ]
    };
    s = storeOpResult(s, false, 'directory not empty');
    expect(s.error).toBe('directory not empty');
    s = storeOpResult(s, true);
    expect(s.error).toBe('directory not empty');
    expect(s.pending).toEqual([]);
  });

  it('applyOpDone keeps a prior op error when the rest of the batch is cancelled', () => {
    const upload = (name: string) => ({ kind: 'upload' as const, name, refresh: 'remote' as const });
    let s: FilesSession = { ...blankFilesSession('web-1'), pending: [upload('a.txt'), upload('b.txt')] };
    s = storeOpResult(s, false, "open 'a.txt': Permission denied");
    s = storeOpResult(s, false, ABORTED_MARK);
    expect(s.error).toBe("open 'a.txt': Permission denied");

    // A cancel by itself is still reported as such.
    s = storeOpResult({ ...blankFilesSession('web-1'), pending: [upload('c.txt')] }, false, ABORTED_MARK);
    expect(s.error).toBe(ABORTED_MARK);
  });

  it('correlates a two-file batch by FIFO order across progress + op-done', () => {
    // Since the core is sequential, the pending op at the front is always the running
    // one: A's progress displays A; A's op-done removes it; then B's progress displays B.
    let s: FilesSession = {
      ...blankFilesSession('web-1'),
      pending: [
        { kind: 'upload', name: 'A', refresh: 'remote' },
        { kind: 'upload', name: 'B', refresh: 'remote' }
      ]
    };
    s = storeProgress(s, { sessionId: 1, transferId: 1, done: 5, total: 10 });
    expect(s.transfer?.name).toBe('A');
    s = storeOpResult(s, true);
    expect(s.transfer).toBeUndefined();
    s = storeProgress(s, { sessionId: 1, transferId: 2, done: 3, total: 3 });
    expect(s.transfer?.name).toBe('B');
    s = storeOpResult(s, true);
    expect(s.pending).toEqual([]);
    expect(s.refresh).toBe('remote');
  });

  it('transferState shows a dispatched transfer as preparing until its first tick', () => {
    const idle = blankFilesSession('web-1');
    expect(transferView(idle)).toBeUndefined();
    const mkdir: FilesSession = { ...idle, pending: [{ kind: 'mkdir', refresh: 'remote' }] };
    expect(transferView(mkdir)).toBeUndefined();

    let s: FilesSession = {
      ...idle,
      pending: [{ kind: 'download', name: 'logs', refresh: 'local' }]
    };
    expect(transferView(s)).toEqual({
      kind: 'download',
      name: 'logs',
      done: 0,
      total: 0,
      preparing: true
    });
    // A folder made of empty files still counts once planned: 0 of 0, not preparing any more.
    s = storeProgress(s, { sessionId: 1, transferId: 3, done: 0, total: 0 });
    expect(transferView(s)).toEqual({
      kind: 'download',
      name: 'logs',
      done: 0,
      total: 0,
      preparing: false
    });
    expect(transferView(storeOpResult(s, true))).toBeUndefined();
  });

  it('formatBytes is human readable', () => {
    expect(humanSize(512)).toBe('512 B');
    expect(humanSize(2048)).toBe('2.0 KB');
    expect(humanSize(5 * 1024 * 1024)).toBe('5.0 MB');
  });
});

describe('rootOf', () => {
  const drives = ['C:\\', 'D:\\'];

  it('finds the drive a local path is on, whatever the letter case', () => {
    expect(rootOfPath('C:\\Users\\me', drives)).toBe('C:\\');
    expect(rootOfPath('d:\\Media', drives)).toBe('D:\\');
    expect(rootOfPath('D:\\', drives)).toBe('D:\\');
  });

  it('has no root for a network share or an unknown drive', () => {
    expect(rootOfPath('\\\\nas\\share', drives)).toBe('');
    expect(rootOfPath('E:\\x', drives)).toBe('');
  });

  it('puts every path under / on a single-root system', () => {
    expect(rootOfPath('/home/me', ['/'])).toBe('/');
  });
});

describe('baseName', () => {
  it('takes the last component of a dropped path', () => {
    expect(leafName('/tmp/album/')).toBe('album');
    expect(leafName('/home/me/back\\slash.txt')).toBe('back\\slash.txt');
    expect(leafName('C:\\Users\\me\\photo.png')).toBe('photo.png');
  });

  it('has no name for a root', () => {
    expect(leafName('/')).toBe('');
    expect(leafName('C:\\')).toBe('');
    expect(leafName('d:')).toBe('');
    expect(leafName('\\\\server\\share')).toBe('');
    expect(leafName('\\\\server\\share\\')).toBe('');
    expect(leafName('\\\\?\\C:\\')).toBe('');
    expect(leafName('\\\\?\\Volume{0b1c}\\')).toBe('');
    expect(leafName('\\\\?\\UNC\\server\\share\\')).toBe('');
  });

  it('names what lies on a share or behind a long path', () => {
    expect(leafName('\\\\server\\share\\album')).toBe('album');
    expect(leafName('\\\\?\\C:\\Users\\me\\photo.png')).toBe('photo.png');
    expect(leafName('\\\\?\\UNC\\server\\share\\album\\')).toBe('album');
  });
});

describe('sftp store', () => {
  it('keeps concurrent sessions isolated and prunes on close', () => {
    filesStore.open(1, 'web-1');
    filesStore.open(2, 'db-1');
    filesStore.listing(1, 'remote', '/a', [entry('one')]);
    filesStore.listing(2, 'remote', '/b', [entry('two'), entry('three')]);

    expect(get(filesStore).get(1)?.remote.path).toBe('/a');
    expect(get(filesStore).get(1)?.remote.entries).toHaveLength(1);
    // A listing belonging to tab 1 never spills into tab 2 — the store is keyed by session id.
    expect(get(filesStore).get(2)?.remote.path).toBe('/b');
    expect(get(filesStore).get(2)?.remote.entries).toHaveLength(2);

    filesStore.remove(1);
    expect(get(filesStore).has(1)).toBe(false);
    expect(get(filesStore).has(2)).toBe(true);
    filesStore.remove(2);
  });

  it('ignores mutations targeting an unknown (closed) session', () => {
    filesStore.listing(999, 'remote', '/gone', [entry('x')]);
    expect(get(filesStore).has(999)).toBe(false);
  });

  it('clearError drops a lingering batch error when a new batch is enqueued', () => {
    filesStore.open(1, 'web-1');
    filesStore.pushOp(1, { kind: 'delete', name: 'logs', refresh: 'remote' });
    filesStore.opDone(1, false, 'directory not empty');
    expect(get(filesStore).get(1)?.error).toBe('directory not empty');
    filesStore.clearError(1);
    expect(get(filesStore).get(1)?.error).toBeUndefined();
    filesStore.remove(1);
  });

  it('sessionError clears the remote pane loading so a failed listing never sticks, but leaves a live local load', () => {
    filesStore.open(1, 'web-1');
    filesStore.beginLoading(1, 'remote');
    filesStore.beginLoading(1, 'local');
    filesStore.sessionError(1, 'ListDir failed: connection reset');
    const s = get(filesStore).get(1);
    expect(s?.error).toBe('ListDir failed: connection reset');
    expect(s?.remote.loading).toBe(false);
    // A remote failure must not clear the spinner of a legitimately in-flight local listing.
    expect(s?.local.loading).toBe(true);
    filesStore.remove(1);
  });
});
