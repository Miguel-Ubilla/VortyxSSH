//! Commands for terminal sessions. They are thin wrappers around the PTY manager
//! and the session registry in `AppRuntime`. Output travels out-of-band over the per-session
//! raw `Channel` — never as a command's return value or a global event; the
//! ids the frontend sees are the registry's public ids.

use tauri::State;
use tauri::ipc::Channel;

use crate::fault::IpcFailure;
use crate::payloads::ShellChunk;
use crate::runtime::AppRuntime;

/// Opens a terminal for `host_name`, streaming raw output into `on_output`. It returns
/// the public session id that the write/resize/close commands use.
#[tauri::command]
#[specta::specta]
pub async fn shell_attach(
    state: State<'_, AppRuntime>,
    host_name: String,
    cols: u16,
    rows: u16,
    on_output: Channel<ShellChunk>,
) -> Result<u64, IpcFailure> {
    // It is async so that it runs on the Tauri async runtime: `ShellRegistry::open` spawns the
    // session task using `tokio::spawn`, which panics ("no reactor running") when called from a
    // sync command on the main thread. This mirrors async `files_connect`/`rescan_inventory`.
    state
        .attach_shell(&host_name, cols, rows, on_output)
        .map_err(|message| IpcFailure { message })
}

/// Forwards keystrokes / pasted bytes to a terminal. Input is
/// low in volume, so the regular `number[]` path works here (only output is raw).
#[tauri::command]
#[specta::specta]
pub fn shell_send(
    state: State<'_, AppRuntime>,
    session_id: u64,
    data: Vec<u8>,
) -> Result<(), IpcFailure> {
    state.shell_input(session_id, &data);
    Ok(())
}

/// Resizes a terminal's layout to `cols` x `rows`.
#[tauri::command]
#[specta::specta]
pub fn shell_resize(
    state: State<'_, AppRuntime>,
    session_id: u64,
    cols: u16,
    rows: u16,
) -> Result<(), IpcFailure> {
    state.shell_resize_to(session_id, cols, rows);
    Ok(())
}

/// Closes a terminal along with its connection. The frontend has already
/// removed the tab, so the resulting `ShellClosed` does not emit `terminal-exited`.
#[tauri::command]
#[specta::specta]
pub fn shell_detach(state: State<'_, AppRuntime>, session_id: u64) -> Result<(), IpcFailure> {
    state.shell_detach(session_id);
    Ok(())
}

/// Pastes into the focused terminal just as the webview's own Ctrl+Shift+V would.
/// WebKitGTK binds that chord to its key symbol, so with a non-Latin layout it never
/// triggers and the frontend requests the paste here instead. The remaining webviews bind it to
/// the physical key and have no need for this.
#[tauri::command]
#[specta::specta]
pub fn shell_paste(webview: tauri::Webview) -> Result<(), IpcFailure> {
    #[cfg(target_os = "linux")]
    webview
        .with_webview(|platform| {
            use webkit2gtk::WebViewExt;
            platform.inner().execute_editing_command("PasteAsPlainText");
        })
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })?;
    #[cfg(not(target_os = "linux"))]
    let _ = webview;
    Ok(())
}
