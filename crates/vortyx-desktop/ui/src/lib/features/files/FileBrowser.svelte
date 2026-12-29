<script lang="ts">
  // A live SFTP tab. There is one instance per SFTP session, kept mounted for the whole
  // life of that session — hidden, not destroyed, when another entity is active — so the pane
  // state survives tab switches. It opens the session on mount, drives both panes through the
  // sftp_* commands, and reads its per-session state from the sftp store (which the
  // `sftp-*` events feed). Local browsing goes through local_list_dir (which returns directly);
  // remote browsing goes through files_list (the result arrives as an event). Semantic tokens only.
  import { onMount, onDestroy, untrack } from 'svelte';
  import { homeDir } from '@tauri-apps/api/path';
  import { getCurrentWebview } from '@tauri-apps/api/webview';
  import { Button, Icon } from '#lib/ui/index.ts';
  import Modal from '#lib/ui/DialogShell.svelte';
  import Select from '#lib/ui/Picker.svelte';
  import SftpPane, { type PaneMenuItem } from '#lib/features/files/FilePane.svelte';
  import type { DirItemPayload } from '#lib/backend/contract.ts';
  import { tabs, type Tab } from '#lib/app/tabs.ts';
  import {
    filesStore,
    selectedEntries,
    dragData,
    collisionCount,
    duplicateName,
    humanSize,
    rootOfPath,
    leafName,
    isSimpleName,
    transferView,
    ABORTED_MARK,
    type PaneId
  } from '#lib/features/files/filesStore.ts';
  import {
    emptyTrail,
    visit,
    step,
    canGoBack,
    canGoForward,
    type PaneTrail
  } from '#lib/features/files/paneTrail.ts';
  import { faultBanner } from '#lib/app/faults.ts';
  import { disguiseText } from '#lib/shared/privacy.ts';
  import { dropCoordinates, onMacOS, onWindows } from '#lib/shared/runtimeOs.ts';
  import {
    openFileSession,
    listRemoteDir,
    closeFileSession,
    uploadFiles,
    downloadFiles,
    createRemoteDir,
    renameRemote,
    deleteRemote,
    previewRemote,
    abortTransfers,
    browseLocalDir,
    getLocalRoots,
    previewLocal
  } from '#lib/backend/gateway.ts';

  let { session, active }: { session: Tab; active: boolean } = $props();

  let remoteSessionId = $state<number | undefined>(undefined);
  let failOpen = $state<string | undefined>(undefined);
  let destroyed = false;
  let paneMirror: string | undefined;

  // Queued mutations, sent out one at a time (see the pump effect). The core's SFTP command
  // channel is bounded and drops on overflow, so a large batch fired all at once would
  // silently lose commands and wedge the op-done FIFO; waiting for the previous op to finish
  // keeps at most one command outstanding. Transfers are flagged so that a cancel also drops
  // the queued ones.
  let pendingSends = $state<Array<{ transfer: boolean; run: () => void }>>([]);

  // A mkdir/rename input that is pending. A rename carries the entry being renamed.
  let prompt = $state<{ kind: 'mkdir' | 'rename'; value: string; target?: DirItemPayload } | null>(null);

  const view = $derived(remoteSessionId != null ? $filesStore.get(remoteSessionId) : undefined);

  // Drive letters on Windows, where `..` stops at the drive the pane is on. Elsewhere there
  // is a single root, so there is nothing to switch.
  let roots = $state<string[]>([]);
  const drive = $derived(view ? rootOfPath(view.local.path, roots) : '');
  // What the selector displays: the drive the pane is on, restored after a drive that failed
  // to list (an empty card reader), so choosing that one again still fires.
  let activeDrive = $derived(drive);

  async function changeDrive(root: string): Promise<void> {
    expected.local = null;
    await reloadLocal(root);
    activeDrive = drive;
  }
  const transfer = $derived(view ? transferView(view) : undefined);

  // Folders are transferred whole, so the Upload/Download buttons accept them like files.
  const localPicked = $derived(view ? selectedEntries(view.local) : []);
  const remotePicked = $derived(view ? selectedEntries(view.remote) : []);
  const soleRemotePick = $derived(remotePicked.length === 1 ? remotePicked[0] : undefined);

  function messageOf(err: unknown): string {
    return err instanceof Error ? err.message : String(err);
  }

  function remoteJoin(dir: string, name: string): string {
    return dir.endsWith('/') ? `${dir}${name}` : `${dir}/${name}`;
  }

  function localJoin(dir: string, name: string): string {
    const sep = dir.includes('\\') && !dir.includes('/') ? '\\' : '/';
    return dir.endsWith(sep) ? `${dir}${name}` : `${dir}${sep}${name}`;
  }

  // Only the most recent local listing is applied: a network drive left for another one can
  // take a long time to fail, and must not then replace the pane the user is on.
  let localTicket = 0;

  async function reloadLocal(path: string): Promise<void> {
    const id = remoteSessionId;
    if (id == null) return;
    const seq = ++localTicket;
    filesStore.beginLoading(id, 'local');
    try {
      const entries = await browseLocalDir(path);
      if (seq === localTicket) filesStore.listing(id, 'local', path, entries);
    } catch (err) {
      if (seq === localTicket) filesStore.paneError(id, 'local', messageOf(err));
    }
  }

  async function fetchRoots(): Promise<void> {
    try {
      roots = await getLocalRoots();
    } catch {
      roots = [];
    }
  }

  function reloadRemote(path: string): void {
    const id = remoteSessionId;
    if (id == null) return;
    filesStore.beginLoading(id, 'remote');
    void listRemoteDir(id, path).catch((err) => filesStore.paneError(id, 'remote', messageOf(err)));
  }

  onMount(() => {
    void (async () => {
      const home = await homeDir().catch(() => '/');
      let id: number;
      try {
        id = await openFileSession(session.hostName);
      } catch (err) {
        tabs.setStatus(session.id, 'failed');
        failOpen = messageOf(err);
        faultBanner.set(messageOf(err));
        return;
      }
      if (destroyed) {
        void closeFileSession(id).catch(() => {});
        return;
      }
      remoteSessionId = id;
      filesStore.open(id, session.hostName);
      void fetchRoots();
      void reloadLocal(home);
      reloadRemote('/');
    })();
  });

  onDestroy(() => {
    destroyed = true;
    if (remoteSessionId != null) {
      void closeFileSession(remoteSessionId).catch(() => {});
      filesStore.remove(remoteSessionId);
    }
  });

  // Reflect the store connection status in the sidebar dot (the sessions store is the
  // sidebar's source of truth); only when it changes, to avoid churning the sessions list.
  $effect(() => {
    if (view && view.status !== paneMirror) {
      paneMirror = view.status;
      tabs.setStatus(session.id, view.status);
    }
  });

  // Send the next queued mutation once the previous one has been acked (pending empty), so
  // that at most one command is outstanding and the bounded core channel never overflows.
  $effect(() => {
    if (!view || view.pending.length > 0 || pendingSends.length === 0) return;
    const [next, ...rest] = pendingSends;
    pendingSends = rest;
    next.run();
  });

  // Once every queued mutation has drained, re-list the affected pane — the FS changed.
  // Gating on an empty pendingSends makes a batch re-list once at the end, not once per op.
  $effect(() => {
    const id = remoteSessionId;
    if (id == null || !view || view.pending.length > 0 || pendingSends.length > 0 || !view.refresh) return;
    const target = view.refresh;
    filesStore.clearRefresh(id);
    // A listing requested in the meantime is where the user went; going back to the old path
    // would pull the pane back. A remote one also sat in the core's queue behind the transfer,
    // so it reflects the change.
    if ((target === 'local' || target === 'both') && !view.local.loading) {
      void reloadLocal(view.local.path);
    }
    if ((target === 'remote' || target === 'both') && !view.remote.loading) {
      reloadRemote(view.remote.path);
    }
  });

  // Folders each pane has shown, for its Back and Forward buttons. `expected` is the folder a
  // Back/Forward step is on its way to: listings that pass through on the way (from fast,
  // repeated clicks) are not recorded as new visits, and anything the user opens by hand
  // clears it.
  let trails = $state<Record<PaneId, PaneTrail>>({ local: emptyTrail(), remote: emptyTrail() });
  const expected: Record<PaneId, string | null> = { local: null, remote: null };

  function load(side: PaneId, path: string): void {
    if (side === 'local') void reloadLocal(path);
    else reloadRemote(path);
  }

  function gotoDir(side: PaneId, entry: DirItemPayload): void {
    expected[side] = null;
    load(side, entry.path);
  }

  function walkTrail(side: PaneId, direction: -1 | 1): void {
    const moved = step(trails[side], direction);
    if (!moved) return;
    trails[side] = moved.trail;
    expected[side] = moved.path;
    load(side, moved.path);
  }

  $effect(() => {
    for (const side of ['local', 'remote'] as const) {
      const path = view?.[side].path;
      if (!path) continue;
      if (expected[side] !== null) {
        if (path === expected[side]) expected[side] = null;
        continue;
      }
      untrack(() => (trails[side] = visit(trails[side], path)));
    }
  });

  function toggleSelect(side: PaneId, path: string): void {
    if (remoteSessionId != null) filesStore.toggleMark(remoteSessionId, side, path);
  }

  async function preview(side: PaneId, entry: DirItemPayload): Promise<void> {
    const id = remoteSessionId;
    if (id == null) return;
    if (side === 'local') {
      try {
        const content = await previewLocal(entry.path);
        filesStore.setPreview(id, { path: entry.path, content });
      } catch (err) {
        faultBanner.set(messageOf(err));
      }
    } else {
      void previewRemote(id, entry.path).catch((err) => faultBanner.set(messageOf(err)));
    }
  }

  // What a right-click on a row offers. Deleting a row that belongs to the marked set takes the
  // whole set with it, as the toolbar button would; any other row is acted upon on its own.
  function localMenu(entry: DirItemPayload): PaneMenuItem[] {
    return [{ label: 'Upload', icon: 'upload', run: () => upload([entry]) }];
  }

  function remoteMenu(entry: DirItemPayload): PaneMenuItem[] {
    const inMarkedSet = remotePicked.some((picked) => picked.path === entry.path);
    const targets = inMarkedSet ? remotePicked : [entry];
    return [
      { label: 'Download', icon: 'download', run: () => download(targets) },
      { label: 'Rename', icon: 'edit', run: () => askName('rename', entry) },
      {
        label: targets.length > 1 ? `Delete ${targets.length} items` : 'Delete',
        icon: 'trash',
        danger: true,
        run: () => remove(targets)
      }
    ];
  }

  // Should a mutating invoke itself reject (it never does for a normal queueOp, but an IPC
  // failure could), pop its pending op so that the dispatch pump does not wedge.
  function reportDispatchFault(id: number): (err: unknown) => void {
    return (err) => {
      faultBanner.set(messageOf(err));
      filesStore.opDone(id, false, messageOf(err));
    };
  }

  function queueOp(actions: Array<() => void>, transfer = false): void {
    if (!actions.length) return;
    // Clear the lingering error of the previous batch only when starting from idle. Stacking
    // onto a batch that is still flushing must not wipe a failure it has already recorded (that
    // error stays visible until the next fresh action — see applyOpDone).
    const flushing = pendingSends.length > 0 || (view?.pending.length ?? 0) > 0;
    if (remoteSessionId != null && !flushing) filesStore.clearError(remoteSessionId);
    pendingSends = [...pendingSends, ...actions.map((run) => ({ transfer, run }))];
  }

  // Stops the running transfer and drops the queued ones; the core cancels whatever was sent
  // before this, so a transfer started afterwards does run.
  function cancelTransfers(): void {
    const id = remoteSessionId;
    if (id == null) return;
    pendingSends = pendingSends.filter((op) => !op.transfer);
    void abortTransfers(id).catch((err) => faultBanner.set(messageOf(err)));
  }

  // A transfer on hold until the user agrees to replace what already exists there.
  let overwrite = $state<{ count: number; dir: string; run: () => void } | null>(null);

  // Runs a transfer of `names` into `dir`, asking beforehand when the listing currently shown
  // there already contains some of them. The listing of a folder row is unknown, so a drop on
  // one goes ahead. Two items headed for one name do not: the second would replace the first
  // without asking.
  function skipCollisions(side: PaneId, names: string[], dir: string, run: () => void): void {
    const pane = view?.[side];
    const ignoreCase = side === 'local' && (onWindows || onMacOS);
    const twice = duplicateName(names, ignoreCase);
    if (twice) {
      faultBanner.set(`Two of the items would both be '${twice}' in ${dir}.`);
      return;
    }
    const count = pane?.path === dir ? collisionCount(names, pane.entries, ignoreCase) : 0;
    if (count > 0) overwrite = { count, dir, run };
    else run();
  }

  function replace(): void {
    const run = overwrite?.run;
    overwrite = null;
    run?.();
  }

  // `dir` falls back to the other pane's current directory; a drop onto a folder row
  // supplies that folder instead.
  function upload(files: Array<Pick<DirItemPayload, 'name' | 'path'>>, dir = view?.remote.path): void {
    const id = remoteSessionId;
    if (id == null || !view || dir == null) return;
    skipCollisions(
      'remote',
      files.map((file) => file.name),
      dir,
      () =>
        queueOp(
          files.map((file) => () => {
            filesStore.pushOp(id, { kind: 'upload', name: file.name, refresh: 'remote' });
            void uploadFiles(id, file.path, remoteJoin(dir, file.name)).catch(reportDispatchFault(id));
          }),
          true
        )
    );
  }

  // The local path is the listed name joined onto `dir`, so only a plain name is accepted.
  function download(files: DirItemPayload[], dir = view?.local.path): void {
    const id = remoteSessionId;
    if (id == null || !view || dir == null) return;
    const odd = files.find((file) => !isSimpleName(file.name, onWindows));
    if (odd) faultBanner.set(`'${odd.name}' is not a name that can be created here.`);
    const plain = files.filter((file) => isSimpleName(file.name, onWindows));
    skipCollisions(
      'local',
      plain.map((file) => file.name),
      dir,
      () =>
        queueOp(
          plain.map((file) => () => {
            filesStore.pushOp(id, { kind: 'download', name: file.name, refresh: 'local' });
            void downloadFiles(id, localJoin(dir, file.name), file.path).catch(reportDispatchFault(id));
          }),
          true
        )
    );
  }

  // --- Dragging and dropping --------------------------------------------------------------
  // Pane-to-pane dragging uses pointer events, not HTML5 drag and drop: Tauri's native
  // file-drop handler (on by default, and required for the drops from the OS below) swallows
  // HTML5 drag events in WebView2. A press turns into a drag only past DRAG_START_PX px, so
  // a click still navigates or previews.
  const DRAG_START_PX = 5;

  interface DropZone {
    side: PaneId;
    /** The directory where the drop lands: a folder row under the pointer, otherwise the
     *  current directory of the pane. */
    dir: string;
    /** Set when `dir` is a folder row, used for its highlight. */
    row?: string;
  }

  let root = $state<HTMLElement>();
  let press: { side: PaneId; entry: DirItemPayload; x: number; y: number } | null = null;
  let drag = $state<{
    from: PaneId;
    files: DirItemPayload[];
    x: number;
    y: number;
    target: DropZone | null;
  } | null>(null);
  // The press went beyond the threshold, whether carrying something or not (`..`): the
  // release must not click the row it ends on, even after Escape.
  let moved = false;
  let suppressNextClick = false;
  // A drag coming from the OS and hovering this view, for the highlight of the remote pane.
  let systemDrop = $state<DropZone | null>(null);

  function finishGesture(): void {
    press = null;
    drag = null;
    moved = false;
  }

  // A hidden view lets go of what it held: no ghost over the entity now shown, no transfer
  // from a release there, and no Replace prompt that comes back with a stale count.
  $effect(() => {
    if (!active) {
      finishGesture();
      systemDrop = null;
      overwrite = null;
    }
  });

  /** The pane (and folder row, if any) of this view under a viewport point. Below the
   *  panes, on the transfer strip, a point goes to the pane above it. */
  function zoneAt(x: number, y: number): DropZone | null {
    if (!view || !root) return null;
    const el = document.elementFromPoint(x, y);
    if (!el || !root.contains(el)) return null;
    const paneNode =
      el.closest<HTMLElement>('[data-pane]') ??
      [...root.querySelectorAll<HTMLElement>('[data-pane]')].find((pane) => {
        const r = pane.getBoundingClientRect();
        return x >= r.left && x < r.right;
      });
    const side = paneNode?.dataset.pane;
    if (side !== 'local' && side !== 'remote') return null;
    const row = el.closest<HTMLElement>('[data-dir-path]')?.dataset.dirPath;
    return { side, dir: row ?? view[side].path, row };
  }

  function beginPress(side: PaneId, entry: DirItemPayload, e: PointerEvent): void {
    if (e.button !== 0 || !view || !active) return;
    press = { side, entry, x: e.clientX, y: e.clientY };
    moved = false;
  }

  function handlePointerMove(e: PointerEvent): void {
    if (!press && !drag) return;
    // The button was released where no pointerup reached this window.
    if ((e.buttons & 1) === 0) {
      finishGesture();
      return;
    }
    if (drag) {
      const target = zoneAt(e.clientX, e.clientY);
      drag = {
        ...drag,
        x: e.clientX,
        y: e.clientY,
        target: target && target.side !== drag.from ? target : null
      };
      return;
    }
    if (!press || !view) return;
    if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < DRAG_START_PX) return;
    moved = true;
    const files = dragData(view[press.side], press.entry);
    const from = press.side;
    press = null;
    if (files.length === 0) return;
    drag = { from, files, x: e.clientX, y: e.clientY, target: null };
  }

  function handlePointerUp(): void {
    const done = drag;
    if (moved) {
      suppressNextClick = true;
      setTimeout(() => (suppressNextClick = false), 0);
    }
    finishGesture();
    if (!active || !done?.target) return;
    if (done.from === 'local') upload(done.files, done.target.dir);
    else download(done.files, done.target.dir);
  }

  function handleKey(e: KeyboardEvent): void {
    if (e.key === 'Escape' && drag) drag = null;
  }

  // Drops from the OS file manager, carrying absolute paths and a position in the webview's
  // own pixels. Only the remote pane takes them; every SFTP view stays mounted, so only the
  // visible one reacts.
  onMount(() => {
    let stopListening: (() => void) | undefined;
    let webview: ReturnType<typeof getCurrentWebview>;
    try {
      webview = getCurrentWebview();
    } catch {
      // Outside the Tauri runtime there is no webview to drop onto; pane to pane still works.
      return;
    }
    // Read anew as each drag arrives: the window may have moved to a screen with a different
    // scale.
    let scale: number | null = null;
    const readPixelRatio = () =>
      void webview.window
        .scaleFactor()
        .then((s) => (scale = s))
        .catch(() => {});
    readPixelRatio();
    void webview
      .onDragDropEvent((event) => {
        if (!active || !view) return;
        const p = event.payload;
        if (p.type === 'leave') {
          systemDrop = null;
          return;
        }
        if (p.type === 'enter') readPixelRatio();
        const at = dropCoordinates(p.position, scale);
        const target = zoneAt(at.x, at.y);
        const remote = target?.side === 'remote' ? target : null;
        if (p.type === 'drop') {
          systemDrop = null;
          if (remote) sendDropped(p.paths, remote.dir);
        } else {
          systemDrop = remote;
        }
      })
      .then((fn) => {
        if (destroyed) fn();
        else stopListening = fn;
      })
      .catch(() => {});
    return () => stopListening?.();
  });

  // Dropped paths are uploaded as they are: the core distinguishes files from folders and
  // walks the folders.
  function sendDropped(paths: string[], dir: string): void {
    const items = paths.map((path) => ({ path, name: leafName(path) }));
    if (items.some((item) => !item.name)) faultBanner.set('A drive or volume cannot be uploaded.');
    upload(
      items.filter((item) => item.name),
      dir
    );
  }

  function guarded<T>(fn: (arg: T) => void): (arg: T) => void {
    return (arg) => {
      if (!suppressNextClick) fn(arg);
    };
  }

  function remove(entries: DirItemPayload[] = remotePicked): void {
    const id = remoteSessionId;
    if (id == null) return;
    queueOp(
      entries.map((entry) => () => {
        filesStore.pushOp(id, { kind: 'delete', name: entry.name, refresh: 'remote' });
        void deleteRemote(id, entry.path).catch(reportDispatchFault(id));
      })
    );
  }

  function askName(kind: 'mkdir' | 'rename', entry: DirItemPayload | undefined = soleRemotePick): void {
    if (kind === 'rename' && entry) {
      prompt = { kind, value: entry.name, target: entry };
    } else if (kind === 'mkdir') {
      prompt = { kind, value: '' };
    }
  }

  function confirmName(): void {
    const id = remoteSessionId;
    if (id == null || !view || !prompt) return;
    const value = prompt.value.trim();
    if (!value) return;
    const dir = view.remote.path;
    if (prompt.kind === 'mkdir') {
      queueOp([
        () => {
          filesStore.pushOp(id, { kind: 'mkdir', refresh: 'remote' });
          void createRemoteDir(id, remoteJoin(dir, value)).catch(reportDispatchFault(id));
        }
      ]);
    } else if (prompt.target) {
      const from = prompt.target.path;
      queueOp([
        () => {
          filesStore.pushOp(id, { kind: 'rename', refresh: 'remote' });
          void renameRemote(id, from, remoteJoin(dir, value)).catch(reportDispatchFault(id));
        }
      ]);
    }
    prompt = null;
  }

  function dismissPreview(): void {
    if (remoteSessionId != null) filesStore.clearPreview(remoteSessionId);
  }

  function progressPercent(done: number, total: number): number {
    return total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;
  }

  const toolClass =
    'inline-flex items-center gap-1 rounded-sm border border-line px-2 py-1 text-xs ' +
    'font-medium text-muted transition hover:border-line-strong hover:bg-accent hover:text-accent-fg ' +
    'focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus ' +
    'disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent ' +
    'disabled:hover:text-muted disabled:hover:border-line';
  const driveChoice =
    'rounded-sm border border-line bg-surface py-1 pl-2.5 text-xs font-medium text-muted ' +
    'transition hover:border-line-strong hover:text-fg ' +
    'focus-visible:outline-hidden focus-visible:ring-2 focus-visible:ring-focus';
  const field =
    'w-full rounded-sm bg-surface-inset px-3 py-2 text-sm text-fg outline-hidden ' +
    'focus-visible:ring-2 focus-visible:ring-focus placeholder:text-faint';
</script>

<svelte:window
  onpointermove={handlePointerMove}
  onpointerup={handlePointerUp}
  onpointercancel={finishGesture}
  onkeydown={handleKey}
/>

{#if active && drag}
  <!-- Tracks the pointer; pointer-events-none keeps the pane beneath it hit-testable. -->
  <div
    class="pointer-events-none fixed z-50 flex items-center gap-1.5 rounded-sm border border-line
      bg-surface px-3 py-1.5 text-xs font-medium text-fg shadow-soft
      {drag.target ? '' : 'opacity-70'}"
    style="left: {drag.x + 14}px; top: {drag.y + 14}px"
    aria-hidden="true"
  >
    <Icon name={drag.from === 'local' ? 'upload' : 'download'} size={13} />
    {drag.files.length === 1 ? drag.files[0].name : `${drag.files.length} items`}
  </div>
{/if}

<!-- bg-surface fills the area behind the macOS traffic lights (no seam); the pt inset
     keeps the panes below them. The select-none while dragging stops the drag from
     selecting text. -->
<div
  bind:this={root}
  class="absolute inset-0 flex flex-col bg-surface
    {active ? '' : 'hidden'} {drag ? 'cursor-grabbing select-none' : ''}"
>
  {#if failOpen}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 p-10 text-center">
      <p class="font-medium">Could not open SFTP on {session.hostName}</p>
      <p class="max-w-md text-sm text-muted">{$disguiseText(failOpen)}</p>
    </div>
  {:else if !view}
    <div class="flex flex-1 items-center justify-center p-10 text-center">
      <p class="text-sm text-muted">Connecting to {session.hostName}…</p>
    </div>
  {:else}
    <div class="grid min-h-0 flex-1 grid-cols-2 divide-x divide-line">
      <SftpPane
        title="Local"
        side="local"
        pane={view.local}
        dropActive={drag?.target?.side === 'local'}
        dropDir={drag?.target?.side === 'local' ? drag.target.row : undefined}
        onNavigate={guarded((e) => gotoDir('local', e))}
        onToggleMark={(p) => toggleSelect('local', p)}
        onPreview={guarded((e) => preview('local', e))}
        onDragStart={(entry, e) => beginPress('local', entry, e)}
        menuActions={localMenu}
        canBack={canGoBack(trails.local)}
        canForward={canGoForward(trails.local)}
        onBack={() => walkTrail('local', -1)}
        onForward={() => walkTrail('local', 1)}
      >
        {#snippet toolbar()}
          {#if roots.length > 1}
            <Select
              bind:value={activeDrive}
              class={driveChoice}
              aria-label="Local drive"
              title="Switch drive"
              onchange={(e) => changeDrive(e.currentTarget.value)}
            >
              {#if !drive}
                <option value="" disabled>Drive</option>
              {/if}
              {#each roots as root (root)}
                <option value={root}>{root.replace(/[\\/]$/, '')}</option>
              {/each}
            </Select>
          {/if}
          <button
            type="button"
            class={toolClass}
            title="Upload marked files and folders to the remote directory"
            disabled={localPicked.length === 0}
            onclick={() => upload(localPicked)}
          >
            <Icon name="upload" size={13} />
            Upload
          </button>
          <button
            type="button"
            class={toolClass}
            title="Refresh"
            aria-label="Refresh local"
            onclick={() => {
              // A drive that was plugged in since then shows up as well.
              void fetchRoots();
              void reloadLocal(view.local.path);
            }}
          >
            <Icon name="refresh" size={13} />
          </button>
        {/snippet}
      </SftpPane>

      <SftpPane
        title={session.hostName}
        side="remote"
        pane={view.remote}
        dropActive={drag?.target?.side === 'remote' || systemDrop != null}
        dropDir={drag?.target?.side === 'remote' ? drag.target.row : systemDrop?.row}
        onNavigate={guarded((e) => gotoDir('remote', e))}
        onToggleMark={(p) => toggleSelect('remote', p)}
        onPreview={guarded((e) => preview('remote', e))}
        onDragStart={(entry, e) => beginPress('remote', entry, e)}
        menuActions={remoteMenu}
        canBack={canGoBack(trails.remote)}
        canForward={canGoForward(trails.remote)}
        onBack={() => walkTrail('remote', -1)}
        onForward={() => walkTrail('remote', 1)}
      >
        {#snippet toolbar()}
          <button
            type="button"
            class={toolClass}
            title="Download marked files and folders to the local directory"
            disabled={remotePicked.length === 0}
            onclick={() => download(remotePicked)}
          >
            <Icon name="download" size={13} />
            Download
          </button>
          <button type="button" class={toolClass} title="New folder" onclick={() => askName('mkdir')}>
            <Icon name="plus" size={13} />
            Folder
          </button>
          <button
            type="button"
            class={toolClass}
            title="Rename the marked entry"
            disabled={!soleRemotePick}
            onclick={() => askName('rename')}
          >
            <Icon name="edit" size={13} />
          </button>
          <button
            type="button"
            class={toolClass}
            title="Delete marked entries"
            aria-label="Delete marked entries"
            disabled={remotePicked.length === 0}
            onclick={() => remove()}
          >
            <Icon name="trash" size={13} />
          </button>
          <button
            type="button"
            class={toolClass}
            title="Refresh"
            aria-label="Refresh remote"
            onclick={() => reloadRemote(view.remote.path)}
          >
            <Icon name="refresh" size={13} />
          </button>
        {/snippet}
      </SftpPane>
    </div>

    {#if transfer}
      <div class="shrink-0 border-t border-line px-4 py-2.5" aria-label="transfer progress">
        <div class="flex items-center justify-between gap-3 text-xs text-muted">
          <span class="min-w-0 truncate">
            {transfer.preparing ? 'Preparing' : transfer.kind === 'upload' ? 'Uploading' : 'Downloading'}
            <span class="font-mono text-fg">{transfer.name}</span>{transfer.preparing ? '…' : ''}
          </span>
          <span class="flex shrink-0 items-center gap-3">
            {#if !transfer.preparing}
              <span class="tabular-nums">
                {humanSize(transfer.done)}{transfer.total > 0 ? ` / ${humanSize(transfer.total)}` : ''}
              </span>
            {/if}
            <button
              type="button"
              class={toolClass}
              title="Cancel transfer"
              aria-label="Cancel transfer"
              onclick={cancelTransfers}
            >
              <Icon name="close" size={13} />
              Cancel
            </button>
          </span>
        </div>
        <div class="mt-1.5 h-1.5 overflow-hidden rounded-sm bg-surface-inset">
          {#if transfer.preparing}
            <!-- No size is known yet, so there is no fraction to show: a pulse indicates work in
                 progress. -->
            <div class="h-full w-1/3 rounded-sm bg-accent motion-safe:animate-pulse"></div>
          {:else}
            <div
              class="h-full rounded-sm bg-accent transition-[width]"
              style="width: {progressPercent(transfer.done, transfer.total)}%"
            ></div>
          {/if}
        </div>
      </div>
    {:else if view.error}
      <!-- A cancel the user requested is news, not a failure. -->
      <div
        class="shrink-0 border-t border-line px-4 py-2 text-xs
          {view.error === ABORTED_MARK ? 'text-muted' : 'text-status-crit'}"
      >
        {$disguiseText(view.error)}
      </div>
    {/if}
  {/if}
</div>

{#if active && prompt}
  <Modal label={prompt.kind === 'mkdir' ? 'New folder' : 'Rename'} onClose={() => (prompt = null)}>
    <form
      onsubmit={(e) => {
        e.preventDefault();
        confirmName();
      }}
    >
      <header class="border-b border-line px-5 py-3.5">
        <h2 class="text-sm font-semibold">
          {prompt.kind === 'mkdir' ? 'New folder' : `Rename ${prompt.target?.name ?? ''}`}
        </h2>
      </header>
      <div class="px-5 py-4">
        <!-- svelte-ignore a11y_autofocus -->
        <input
          autofocus
          bind:value={prompt.value}
          class={field}
          placeholder={prompt.kind === 'mkdir' ? 'Folder name' : 'New name'}
          aria-label={prompt.kind === 'mkdir' ? 'Folder name' : 'New name'}
        />
      </div>
      <footer class="flex justify-end gap-2 border-t border-line px-5 py-3">
        <button
          type="button"
          class="rounded-sm px-4 py-2 text-sm text-muted transition hover:bg-surface-inset hover:text-fg"
          onclick={() => (prompt = null)}
        >
          Cancel
        </button>
        <button
          type="submit"
          class="rounded-sm bg-accent px-5 py-2 text-sm font-medium text-accent-fg transition hover:opacity-90 disabled:opacity-50"
          disabled={!prompt.value.trim()}
        >
          {prompt.kind === 'mkdir' ? 'Create' : 'Rename'}
        </button>
      </footer>
    </form>
  </Modal>
{/if}

{#if active && overwrite}
  <Modal label="Replace existing items" onClose={() => (overwrite = null)}>
    <div class="space-y-3 px-5 py-4">
      <h2 class="text-sm font-semibold">Replace existing items</h2>
      <p class="text-sm text-muted">
        {overwrite.count} item(s) already exist in <span class="font-mono">{overwrite.dir}</span>. Folders are
        merged and files with the same name are replaced.
      </p>
      <div class="flex justify-end gap-2 pt-1">
        <Button variant="ghost" onclick={() => (overwrite = null)}>Cancel</Button>
        <Button variant="primary" onclick={replace}>Replace</Button>
      </div>
    </div>
  </Modal>
{/if}

{#if active && view?.preview}
  <Modal label="File preview" onClose={dismissPreview}>
    <header class="border-b border-line px-5 py-3.5">
      <h2 class="truncate font-mono text-xs text-muted" title={view.preview.path}>
        {view.preview.path}
      </h2>
    </header>
    <div class="min-h-0 flex-1 overflow-auto px-5 py-4">
      {#if view.preview.content.length === 0}
        <p class="text-sm text-faint">Empty file.</p>
      {:else}
        <pre class="select-text whitespace-pre-wrap break-words font-mono text-xs text-fg">{view.preview
            .content}</pre>
      {/if}
    </div>
    <footer class="flex justify-end border-t border-line px-5 py-3">
      <button
        type="button"
        class="rounded-sm px-4 py-2 text-sm text-muted transition hover:bg-surface-inset hover:text-fg"
        onclick={dismissPreview}
      >
        Close
      </button>
    </footer>
  </Modal>
{/if}
