//! SFTP session commands. `files_connect` awaits the core connect and spawns a per-session
//! forwarder that stamps every `sftp-*` event with the session id of the tab; the remote
//! ops are thin `FilesOrder` enqueues whose results come back as events. Local filesystem
//! listing/preview return directly — the GUI never emits `LocalFolderListed`.

use tauri::{AppHandle, State};
use tokio::sync::mpsc;

use vortyx_engine::notices::EngineEvent;
use vortyx_engine::ssh::files::{
    FilesOrder, FilesWorker, list_local as core_list_local_dir, local_mounts,
    peek_local as core_preview_local_file,
};
use vortyx_engine::ssh::keyring;
use vortyx_engine::ssh::secrets::SecretAsker;

use crate::fault::IpcFailure;
use crate::payloads::DirItemPayload;
use crate::relay;
use crate::runtime::AppRuntime;

/// Buffer of the dedicated core-event channel of a tab. It comfortably absorbs the connect
/// ack plus a burst of transfer-progress ticks before the forwarder drains them.
const FILES_EVENT_CAPACITY: usize = 256;

/// Opens an SFTP session for `host_name`. Awaits the core connect, registers the manager
/// under a fresh public id, and spawns the per-session forwarder; the `sftp-connected` ack
/// then arrives stamped with that id.
#[tauri::command]
#[specta::specta]
pub async fn files_connect(
    app: AppHandle,
    state: State<'_, AppRuntime>,
    host_name: String,
) -> Result<u64, IpcFailure> {
    let host = state.entry_named(&host_name).ok_or_else(|| IpcFailure {
        message: format!("unknown host '{host_name}'"),
    })?;
    // One dedicated channel per tab: its owner is the session id, so the forwarder can
    // attribute the session-less `sftp-*` events of the core to this tab.
    let (tx, rx) = mpsc::channel::<EngineEvent>(FILES_EVENT_CAPACITY);
    // The prompt is sent on the engine channel: the own channel of this tab carries only
    // `sftp-*` events.
    let prompter = SecretAsker::new(state.bus(), &host_name);
    let manager = match FilesWorker::attach(&host, tx, prompter).await {
        Ok(manager) => manager,
        Err(e) => {
            if let Some(path) = vortyx_engine::ssh::remote::needs_passphrase(&e) {
                keyring::request_passphrase(&state.bus(), &host_name, path).await;
            }
            // The entire chain: the core wraps the cause in "SFTP SSH connect".
            return Err(IpcFailure {
                message: format!("{e:#}"),
            });
        }
    };
    let session_id = state.register_files(manager);
    tauri::async_runtime::spawn(relay::pump_files_events(app, session_id, rx));
    Ok(session_id)
}

/// Lists a remote directory; the result arrives as `sftp-dir-listed`.
#[tauri::command]
#[specta::specta]
pub fn files_list(
    state: State<'_, AppRuntime>,
    session_id: u64,
    path: String,
) -> Result<(), IpcFailure> {
    state.dispatch_files(session_id, FilesOrder::ListDir(path));
    Ok(())
}

/// Uploads a local file or folder to a remote path. Allocates a transfer id owned by this
/// session so that `transfer-progress` is routed back to the tab.
#[tauri::command]
#[specta::specta]
pub fn files_push(
    state: State<'_, AppRuntime>,
    session_id: u64,
    local: String,
    remote: String,
) -> Result<(), IpcFailure> {
    let transfer_id = state.next_transfer_id(session_id);
    state.dispatch_files(
        session_id,
        FilesOrder::Upload {
            local,
            remote,
            transfer_id,
        },
    );
    Ok(())
}

/// Downloads a remote file or folder to a local path. See `files_push` for the routing of
/// the transfer id. `local` ends in the name the server listed, which the frontend checks
/// is a single plain name; the core keeps every name of a folder inside the destination.
#[tauri::command]
#[specta::specta]
pub fn files_pull(
    state: State<'_, AppRuntime>,
    session_id: u64,
    local: String,
    remote: String,
) -> Result<(), IpcFailure> {
    let transfer_id = state.next_transfer_id(session_id);
    state.dispatch_files(
        session_id,
        FilesOrder::Download {
            remote,
            local,
            transfer_id,
        },
    );
    Ok(())
}

/// Creates a remote directory; completion arrives as `sftp-op-done`.
#[tauri::command]
#[specta::specta]
pub fn files_make_dir(
    state: State<'_, AppRuntime>,
    session_id: u64,
    path: String,
) -> Result<(), IpcFailure> {
    state.dispatch_files(session_id, FilesOrder::MkDir(path));
    Ok(())
}

/// Renames / moves a remote path.
#[tauri::command]
#[specta::specta]
pub fn files_move(
    state: State<'_, AppRuntime>,
    session_id: u64,
    from: String,
    to: String,
) -> Result<(), IpcFailure> {
    state.dispatch_files(session_id, FilesOrder::Rename { from, to });
    Ok(())
}

/// Deletes a remote file (the core falls back to an empty directory).
#[tauri::command]
#[specta::specta]
pub fn files_remove(
    state: State<'_, AppRuntime>,
    session_id: u64,
    path: String,
) -> Result<(), IpcFailure> {
    state.dispatch_files(session_id, FilesOrder::Delete(path));
    Ok(())
}

/// Reads the preview bytes of a remote file; they arrive as `file-preview`.
#[tauri::command]
#[specta::specta]
pub fn files_peek(
    state: State<'_, AppRuntime>,
    session_id: u64,
    path: String,
) -> Result<(), IpcFailure> {
    state.dispatch_files(session_id, FilesOrder::ReadPreview(path));
    Ok(())
}

/// Cancels the transfer that this session is running. It stops at its next step, and its
/// `sftp-op-done` reports the cancellation.
#[tauri::command]
#[specta::specta]
pub fn files_abort(state: State<'_, AppRuntime>, session_id: u64) -> Result<(), IpcFailure> {
    state.abort_files(session_id);
    Ok(())
}

/// Closes an SFTP session and its connection, and stops its transfer.
#[tauri::command]
#[specta::specta]
pub fn files_disconnect(state: State<'_, AppRuntime>, session_id: u64) -> Result<(), IpcFailure> {
    state.drop_files(session_id);
    Ok(())
}

/// Lists a local directory. Returns directly, off the async worker; the GUI never emits
/// `LocalFolderListed`. The core prepends a `..` entry and sorts directories first.
#[tauri::command]
#[specta::specta]
pub async fn local_list_dir(path: String) -> Result<Vec<DirItemPayload>, IpcFailure> {
    // The entire chain: the OS reason ("Access is denied") is the useful part.
    let entries = core_list_local_dir(&path).await.map_err(|e| IpcFailure {
        message: format!("{e:#}"),
    })?;
    Ok(entries.iter().map(DirItemPayload::from).collect())
}

/// The roots the local pane can switch to: each drive letter on Windows, and `/` on
/// every other platform.
#[tauri::command]
#[specta::specta]
pub fn list_drive_roots() -> Vec<String> {
    local_mounts()
}

/// Reads up to 4 KiB of a local file as UTF-8, for preview.
#[tauri::command]
#[specta::specta]
pub async fn local_peek(path: String) -> Result<String, IpcFailure> {
    core_preview_local_file(&path)
        .await
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })
}
