import { writable } from 'svelte/store';
import type { DirItemPayload, TransferTickPayload } from '#lib/backend/contract.ts';

// SFTP state for each session of the dual-pane browser, indexed by
// the backend public session id — the id carried by the `sftp-*` events, which lets the
// router send every event to the correct tab. Logic for navigation, marking and transfers
// sits here in the form of pure reducers, keeping it unit-testable; `SftpView.svelte`
// is only a thin view and dispatcher.

export type PaneId = 'local' | 'remote';
type FilesLinkState = 'connecting' | 'connected' | 'failed';
type FileOpKind = 'upload' | 'download' | 'mkdir' | 'rename' | 'delete';

/** Browsing state of one side: the current directory, its entries and the marked set. */
export interface PaneState {
  path: string;
  entries: DirItemPayload[];
  loading: boolean;
  /** Paths of the marked entries — the targets of batch transfer/delete. */
  marked: Set<string>;
  error?: string;
}

/** Transfer reporting progress at this moment (one at a time — the core is sequential). */
interface TransferJob {
  kind: 'upload' | 'download';
  name: string;
  done: number;
  total: number;
}

/** A file preview (from a remote `file-peek` event, or a local read) displayed in a modal. */
interface FilePreview {
  path: string;
  content: string;
}

/** Error in the core's own words that `files-op-finished` gives for a cancelled transfer. */
export const ABORTED_MARK = 'Transfer cancelled';

// A mutating op that waits for its `files-op-finished`. Since the core handles commands
// sequentially, op-done events come back in the order issued — this FIFO matches each
// op-done with the op that caused it (the contract has no op id,). `refresh` is the pane
// whose listing the op makes stale.
interface QueuedOp {
  kind: FileOpKind;
  name?: string;
  refresh: PaneId;
}

export interface FilesSession {
  hostName: string;
  status: FilesLinkState;
  local: PaneState;
  remote: PaneState;
  pending: QueuedOp[];
  transfer?: TransferJob;
  preview?: FilePreview;
  /** Most recent operation error, shown in the UI until the next successful action. */
  error?: string;
  /** Pane(s) to list again once `pending` empties (a mutation altered the FS); the
   *  component does the listing and clears this. */
  refresh?: PaneId | 'both';
}

function blankPane(): PaneState {
  return { path: '', entries: [], loading: true, marked: new Set() };
}

/** A new session in the connecting state, with both panes empty. */
export function blankFilesSession(hostName: string): FilesSession {
  return {
    hostName,
    status: 'connecting',
    local: blankPane(),
    remote: blankPane(),
    pending: []
  };
}

/** A directory listing arrived for a pane: swap in the entries at `path` and clear marks. */
export function storeListing(pane: PaneState, path: string, entries: DirItemPayload[]): PaneState {
  return { ...pane, path, entries, loading: false, marked: new Set(), error: undefined };
}

/** Flip an entry's marked state (the batch transfer/delete set). */
export function toggleSelect(pane: PaneState, path: string): PaneState {
  const marked = new Set(pane.marked);
  if (marked.has(path)) marked.delete(path);
  else marked.add(path);
  return { ...pane, marked };
}

/** Marked entries in listing order — the steady sequence that a batch transfer follows. */
export function selectedEntries(pane: PaneState): DirItemPayload[] {
  return pane.entries.filter((e) => pane.marked.has(e.path));
}

/** A name the way a file system compares it: `caseless` for one that disregards case, as
 *  Windows and macOS do by default. macOS also treats an accented letter, composed or
 *  not, as identical; Windows does not, and at most gets an unneeded question. */
function entrySortKey(name: string, caseless: boolean): string {
  return caseless ? name.normalize('NFC').toLowerCase() : name;
}

/** Count of `names` that the listing `entries` already contains: what a transfer into its
 *  directory would overwrite, or merge into when it is a folder. */
export function collisionCount(names: string[], entries: DirItemPayload[], caseless: boolean): number {
  const there = new Set(entries.filter((e) => e.name !== '..').map((e) => entrySortKey(e.name, caseless)));
  return names.filter((name) => there.has(entrySortKey(name, caseless))).length;
}

/** A name in `names` that would end up on the same target as an earlier one: two files
 *  dropped from different folders, or `A.txt` and `a.txt` where case is ignored. */
export function duplicateName(names: string[], caseless: boolean): string | undefined {
  const seen = new Set<string>();
  return names.find((name) => {
    const key = entrySortKey(name, caseless);
    if (seen.has(key)) return true;
    seen.add(key);
    return false;
  });
}

/** Tells whether a name listed by the server can be created locally as is: a single plain
 *  path component. Anything else, joined onto a local folder, would end up beneath it,
 *  unseen by the Replace check. On Windows `\\` is a separator as well. */
export function isSimpleName(name: string, windows: boolean): boolean {
  if (['', '.', '..'].includes(name) || name.includes('/')) return false;
  return !(windows && name.includes('\\'));
}

/** What is carried by dragging `entry`: all marked entries when `entry` is among them,
 *  otherwise `entry` by itself. Folders go along with all their contents; `..` cannot be
 *  transferred, so dragging it carries nothing. */
export function dragData(pane: PaneState, entry: DirItemPayload): DirItemPayload[] {
  if (entry.name === '..') return [];
  if (pane.marked.has(entry.path)) return selectedEntries(pane);
  return [entry];
}

/** Root from `roots` that `path` is located under, or '' if none (a network share).
 *  Drive letters are compared without regard to case, as Windows does. */
export function rootOfPath(path: string, roots: string[]): string {
  const lower = path.toLowerCase();
  return roots.find((root) => lower.startsWith(root.toLowerCase())) ?? '';
}

// A Windows path made up of a root alone: a drive, a share ('\\\\server\\share'), or a drive,
// share or volume written in the long form beginning with '\\\\?\\'.
const DRIVE_ROOT_RE = /^(?:[a-z]:|\\\\[?.]\\(?:unc\\[^\\]+\\[^\\]+|[^\\]+)|\\\\[^\\]+\\[^\\]+)\\?$/i;

/** Name under which a local path is uploaded: its final component, or '' for a root
 *  ('/', 'C:\\', '\\\\server\\share'), which has no name to be given on the server. A path
 *  lacking '/' is a Windows one, where '\\' separates; elsewhere '\\' belongs to a name. */
export function leafName(path: string): string {
  const sep = path.includes('/') ? '/' : '\\';
  if (sep === '\\' && DRIVE_ROOT_RE.test(path)) return '';
  return path.split(sep).filter(Boolean).at(-1) ?? '';
}

/** Byte size in human-readable form, for a listing row or a transfer bar. */
export function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

const DATE_SHORT = new Intl.DateTimeFormat(undefined, {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit'
});
const DATE_LONG = new Intl.DateTimeFormat(undefined, {
  dateStyle: 'full',
  timeStyle: 'medium'
});

/** Date of a listing row from Unix seconds, or an em dash if the time is unknown.
 *  `full` yields the long form used in the hover title. */
export function humanDate(secs: number | null | undefined, full = false): string {
  if (secs == null || !Number.isFinite(secs)) return '—';
  const date = new Date(secs * 1000);
  if (Number.isNaN(date.getTime())) return '—';
  return (full ? DATE_LONG : DATE_SHORT).format(date);
}

/** Broaden the pending refresh target: two distinct sides merge into `both`. */
export function mergeListing(current: PaneId | 'both' | undefined, next: PaneId): PaneId | 'both' {
  if (!current || current === next) return next;
  return 'both';
}

/** Incorporate a `transfer-tick` tick. The transfer's kind/name are taken from the front
 *  pending op — always the op currently running, since the core is sequential —
 *  so the frontend never has to know the backend-allocated transfer id beforehand. */
export function storeProgress(session: FilesSession, p: TransferTickPayload): FilesSession {
  const front = session.pending[0];
  if (!front || (front.kind !== 'upload' && front.kind !== 'download')) return session;
  return {
    ...session,
    transfer: { kind: front.kind, name: front.name ?? '', done: p.done, total: p.total }
  };
}

/** Content of the transfer strip: the last tick of the running transfer or, between its
 *  dispatch and the first tick (the core may take a while walking a folder), a note that
 *  it is being prepared. */
export function transferView(session: FilesSession): (TransferJob & { preparing: boolean }) | undefined {
  if (session.transfer) return { ...session.transfer, preparing: false };
  const front = session.pending[0];
  if (front?.kind !== 'upload' && front?.kind !== 'download') return undefined;
  return { kind: front.kind, name: front.name ?? '', done: 0, total: 0, preparing: true };
}

/** Incorporate a `files-op-finished`: pop the front pending op (FIFO), record its refresh
 *  target, clear the transfer display when it was a transfer, and show any error. */
export function storeOpResult(session: FilesSession, ok: boolean, error?: string): FilesSession {
  if (session.pending.length === 0) return session;
  const [front, ...rest] = session.pending;
  const wasTransfer = front.kind === 'upload' || front.kind === 'download';
  // The success of a later op must NOT erase the failure of an earlier op in the same batch —
  // that would quietly hide e.g. a non-empty-folder delete next to a deleted sibling. Nor
  // may the user's own cancel do so. The error remains until the next batch clears it
  // (`clearError`, called on enqueue).
  const keep = ok || (error === ABORTED_MARK && session.error != null);
  return {
    ...session,
    pending: rest,
    refresh: mergeListing(session.refresh, front.refresh),
    error: keep ? session.error : (error ?? 'Operation failed'),
    transfer: wasTransfer ? undefined : session.transfer
  };
}

function createFilesStore() {
  const { subscribe, update } = writable<Map<number, FilesSession>>(new Map());

  /** Run `fn` on one session; does nothing if the id is unknown (a closed tab). */
  function mut(id: number, fn: (s: FilesSession) => FilesSession): void {
    update((m) => {
      const session = m.get(id);
      if (!session) return m;
      const next = new Map(m);
      next.set(id, fn(session));
      return next;
    });
  }

  return {
    subscribe,
    /** Add a newly opened session (called after `files_connect` resolves). */
    open(id: number, hostName: string): void {
      update((m) => new Map(m).set(id, blankFilesSession(hostName)));
    },
    setStatus(id: number, status: FilesLinkState): void {
      mut(id, (s) => ({ ...s, status }));
    },
    /** Flag a pane as loading ahead of sending a listing request. */
    beginLoading(id: number, side: PaneId): void {
      mut(id, (s) => ({ ...s, [side]: { ...s[side], loading: true } }));
    },
    listing(id: number, side: PaneId, path: string, entries: DirItemPayload[]): void {
      mut(id, (s) => ({ ...s, [side]: storeListing(s[side], path, entries) }));
    },
    paneError(id: number, side: PaneId, error: string): void {
      mut(id, (s) => ({ ...s, [side]: { ...s[side], loading: false, error } }));
    },
    toggleMark(id: number, side: PaneId, path: string): void {
      mut(id, (s) => ({ ...s, [side]: toggleSelect(s[side], path) }));
    },
    pushOp(id: number, op: QueuedOp): void {
      mut(id, (s) => ({ ...s, pending: [...s.pending, op] }));
    },
    progress(id: number, p: TransferTickPayload): void {
      mut(id, (s) => storeProgress(s, p));
    },
    opDone(id: number, ok: boolean, error?: string): void {
      mut(id, (s) => storeOpResult(s, ok, error));
    },
    setPreview(id: number, preview: FilePreview): void {
      mut(id, (s) => ({ ...s, preview }));
    },
    clearPreview(id: number): void {
      mut(id, (s) => ({ ...s, preview: undefined }));
    },
    clearRefresh(id: number): void {
      mut(id, (s) => ({ ...s, refresh: undefined }));
    },
    /** Discard the displayed op error — called when a new batch is enqueued, so a new
     *  action begins clean, whereas a finished batch's error stayed visible until now. */
    clearError(id: number): void {
      mut(id, (s) => ({ ...s, error: undefined }));
    },
    /** A soft error (e.g. a failed listing reported as `files-disconnected`). The
     *  core emits it solely for a remote `ListDir`, so only the remote pane's loading is
     *  cleared (leaving it set strands the pane on "Loading…"); a legitimate in-flight
     *  local listing keeps its own spinner. */
    sessionError(id: number, error: string): void {
      mut(id, (s) => ({ ...s, error, remote: { ...s.remote, loading: false } }));
    },
    remove(id: number): void {
      update((m) => {
        if (!m.has(id)) return m;
        const next = new Map(m);
        next.delete(id);
        return next;
      });
    }
  };
}

export const filesStore = createFilesStore();
