// Lightweight typed wrappers around the generated command bindings.
// Components use these and never call `invoke` directly.

import type { Channel } from '@tauri-apps/api/core';
import { commands } from '#lib/backend/contract.ts';
import type {
  DirItemPayload,
  HostPayload,
  HostDraftPayload,
  StoredKeyPayload,
  RecipePayload,
  ShellChunk,
  TrayCapabilityPayload,
  UpdatePrefsPayload,
  ReleaseNoticePayload,
  BackupPreviewPayload,
  BackupReportPayload
} from '#lib/backend/contract.ts';

export async function getInventory(): Promise<HostPayload[]> {
  const res = await commands.fetchInventory();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Re-read hosts from disk and (re)start the pollers; emits `inventory-loaded` to all. */
export async function reloadInventory(): Promise<void> {
  const res = await commands.rescanInventory();
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Create or modify a manual host in `hosts.toml`. Afterwards call `rescanInventory`
 *  to refresh. */
export async function storeHost(input: HostDraftPayload): Promise<void> {
  const res = await commands.upsertHostEntry(input);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Remove a manual host given its name. A name that is missing / from the SSH config
 *  succeeds as a no-op. */
export async function removeHost(name: string): Promise<void> {
  const res = await commands.removeHostEntry(name);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Return the reusable SSH keys that Vortyx SSH manages. */
export async function getVaultKeys(): Promise<StoredKeyPayload[]> {
  const res = await commands.listStoredKeys();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Check a pasted SSH private key and save it under `~/.config/vortyx-desktop/keys/`. */
export async function addVaultKey(name: string, privateKey: string): Promise<StoredKeyPayload> {
  const res = await commands.importKey(name, privateKey);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Remove a managed SSH key identified by its id. */
export async function deleteVaultKey(id: string): Promise<void> {
  const res = await commands.discardKey(id);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Load the stored snippets from the shared `snippets.toml`. */
export async function getRecipes(): Promise<RecipePayload[]> {
  const res = await commands.listRecipes();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Insert or update a snippet by name, then save the entire list. */
export async function saveRecipe(snippet: RecipePayload): Promise<void> {
  const res = await commands.storeRecipe(snippet);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Remove the snippet called `name` and save. */
export async function deleteRecipe(name: string): Promise<void> {
  const res = await commands.dropRecipe(name);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Execute a snippet on one or several hosts; results come back as `recipe-outcome`
 *  events. */
export async function executeRecipe(
  snippetName: string,
  hostNames: string[],
  params: Record<string, string>
): Promise<void> {
  const res = await commands.runRecipe(snippetName, hostNames, params);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Start a terminal for `hostName`, sending raw output to `onOutput`; gives back the
 *  public session id that the write/resize/close wrappers use (/). */
export async function openShell(
  hostName: string,
  cols: number,
  rows: number,
  onOutput: Channel<ShellChunk>
): Promise<number> {
  const res = await commands.shellAttach(hostName, cols, rows, onOutput);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Deliver keystrokes (UTF-8 bytes) to a terminal. */
export async function writeShell(sessionId: number, data: number[]): Promise<void> {
  const res = await commands.shellSend(sessionId, data);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Resize a terminal's layout to `cols` x `rows`. */
export async function resizeShell(sessionId: number, cols: number, rows: number): Promise<void> {
  const res = await commands.shellResize(sessionId, cols, rows);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Shut down a terminal along with its connection. Repeating it for an id already closed
 *  is harmless. */
export async function closeShell(sessionId: number): Promise<void> {
  const res = await commands.shellDetach(sessionId);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Start an SFTP session for `hostName`; gives back the public session id used by the sftp_*
 *  wrappers and carried by the tab's `sftp-*` events (/). */
export async function openFileSession(hostName: string): Promise<number> {
  const res = await commands.filesConnect(hostName);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Get the contents of a remote directory; the result is delivered as `files-listed`. */
export async function listRemoteDir(sessionId: number, path: string): Promise<void> {
  const res = await commands.filesList(sessionId, path);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Send a local file or folder to a remote path; progress is delivered as `transfer-tick`. */
export async function uploadFiles(sessionId: number, local: string, remote: string): Promise<void> {
  const res = await commands.filesPush(sessionId, local, remote);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Fetch a remote file or folder into a local path; progress arrives as
 *  `transfer-tick` events. */
export async function downloadFiles(sessionId: number, local: string, remote: string): Promise<void> {
  const res = await commands.filesPull(sessionId, local, remote);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Make a remote directory; completion is delivered as `files-op-finished`. */
export async function createRemoteDir(sessionId: number, path: string): Promise<void> {
  const res = await commands.filesMakeDir(sessionId, path);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Rename or move a remote path; completion is delivered as `files-op-finished`. */
export async function renameRemote(sessionId: number, from: string, to: string): Promise<void> {
  const res = await commands.filesMove(sessionId, from, to);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Remove a remote file (or an empty directory); completion is delivered as
 *  `files-op-finished`. */
export async function deleteRemote(sessionId: number, path: string): Promise<void> {
  const res = await commands.filesRemove(sessionId, path);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Ask for a preview of a remote file; its bytes are delivered as `file-peek`. */
export async function previewRemote(sessionId: number, path: string): Promise<void> {
  const res = await commands.filesPeek(sessionId, path);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Stop the transfer running in the session; its `files-op-finished` reports the
 *  cancellation. */
export async function abortTransfers(sessionId: number): Promise<void> {
  const res = await commands.filesAbort(sessionId);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Shut down an SFTP session and its connection. Repeating it for an id already closed
 *  is harmless. */
export async function closeFileSession(sessionId: number): Promise<void> {
  const res = await commands.filesDisconnect(sessionId);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Get the contents of a local directory (returned directly — no event). */
export async function browseLocalDir(path: string): Promise<DirItemPayload[]> {
  const res = await commands.localListDir(path);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Roots that the local pane is able to switch to: drive letters on Windows, `/` on
 *  other systems. */
export async function getLocalRoots(): Promise<string[]> {
  return commands.listDriveRoots();
}

/** Load as much as 4 KiB of a local file, as UTF-8, for previewing. */
export async function previewLocal(path: string): Promise<string> {
  const res = await commands.localPeek(path);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Begin automatic SSH-key setup for a host; progress and the outcome are delivered as
 *  `key-setup-*` events. Fire-and-forget — here only an unknown host causes a rejection. */
export async function startKeyInstall(hostName: string): Promise<void> {
  const res = await commands.beginProvision(hostName);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Launch (or relaunch) a host's tunnel; its progress is delivered as `forward-state-changed`.
 * An unknown host, or one lacking port forwards, is rejected. */
export async function startTunnel(hostName: string): Promise<void> {
  const res = await commands.forwardStart(hostName);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Halt a host's tunnel; does nothing if none is running. */
export async function stopTunnel(hostName: string): Promise<void> {
  const res = await commands.forwardStop(hostName);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Paste into the focused terminal using the webview's own paste, covering the Ctrl+Shift+V
 *  that WebKitGTK fails to catch with a non-Latin layout. */
export async function pasteToShell(): Promise<void> {
  const res = await commands.shellPaste();
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Enable or disable minimizing and closing to the tray; resolves with what this desktop
 *  supports. */
export async function applyTrayPrefs(
  minimizeToTray: boolean,
  closeToTray: boolean
): Promise<TrayCapabilityPayload> {
  const res = await commands.configureTray(minimizeToTray, closeToTray);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Trigger a metric poll of every host right away. */
export async function pollNow(): Promise<void> {
  const res = await commands.resampleMetrics();
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Look on GitHub for a newer release; `null` signals that it is up to date. */
export async function checkForRelease(): Promise<ReleaseNoticePayload | null> {
  const res = await commands.probeRelease();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Fetch and install the newest desktop bundle. If the updater is not set up
 *  for the platform, it reports "not available yet". */
export async function installRelease(): Promise<void> {
  const res = await commands.applyRelease();
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Load the update-checker preferences from the shared config. */
export async function getUpdatePrefs(): Promise<UpdatePrefsPayload> {
  const res = await commands.readUpdatePrefs();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Save the update-checker preferences into the shared config. */
export async function setUpdatePrefs(config: UpdatePrefsPayload): Promise<void> {
  const res = await commands.writeUpdatePrefs(config);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Returns `true` when the app is locked behind the startup password. */
export async function getAppLockStatus(): Promise<boolean> {
  const res = await commands.appLockStatus();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Verifies `password` and unlocks the app when it matches. */
export async function unlockApp(password: string): Promise<boolean> {
  const res = await commands.unlockApp(password);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Exits the application immediately from the lock screen. */
export async function quitApp(): Promise<void> {
  const res = await commands.quitApp();
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Returns whether the startup password lock is enabled in `config.toml`. */
export async function getAppLockEnabled(): Promise<boolean> {
  const res = await commands.readAppLockEnabled();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Enables, updates, or disables the startup password lock. */
export async function configureAppLock(
  currentPassword: string | null,
  newPassword: string | null
): Promise<boolean> {
  const res = await commands.configureAppLock(currentPassword, newPassword);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Choose where to save, then write the whole configuration there. With a `password` the
 *  file is sealed and carries passwords and private keys; without one it carries neither.
 *  `ui` is the interface preferences as JSON text. Resolves to the saved path, or `null`
 *  when the dialog was dismissed. */
export async function exportBackup(password: string | null, ui: string | null): Promise<string | null> {
  const res = await commands.backupExport(password, ui);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Ask which backup file to import; `null` when the dialog was dismissed. */
export async function chooseBackup(): Promise<string | null> {
  const res = await commands.backupChoose();
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Read a backup file without importing it: its version, what it holds, and whether it
 *  still needs a password. */
export async function inspectBackup(path: string, password: string | null): Promise<BackupPreviewPayload> {
  const res = await commands.backupInspect(path, password);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Merge a backup into this machine's configuration. */
export async function importBackup(path: string, password: string | null): Promise<BackupReportPayload> {
  const res = await commands.backupImport(path, password);
  if (res.status === 'error') throw new Error(res.error.message);
  return res.data;
}

/** Unlock an identity file using `passphrase` and keep it cached for this process. */
export async function answerPassphrase(keyPath: string, passphrase: string): Promise<void> {
  const res = await commands.submitPassphrase(keyPath, passphrase);
  if (res.status === 'error') throw new Error(res.error.message);
}

/** Reply to a login's password prompt; passing `null` cancels the login. */
export async function provideLogin(requestId: number, password: string | null): Promise<void> {
  const res = await commands.submitPassword(requestId, password);
  if (res.status === 'error') throw new Error(res.error.message);
}
