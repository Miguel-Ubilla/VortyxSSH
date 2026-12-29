//! Port forwarding: starting and stopping the tunnel of a host. Progress
//! is delivered through the bridge as `tunnel-status-changed`.

use tauri::State;

use crate::fault::IpcFailure;
use crate::runtime::AppRuntime;

/// Starts the tunnel of `hostName`, or restarts it when one is already running. It is
/// async since the tunnel gets spawned onto the Tauri runtime.
#[tauri::command]
#[specta::specta]
pub async fn forward_start(
    host_name: String,
    state: State<'_, AppRuntime>,
) -> Result<(), IpcFailure> {
    state
        .start_forward(&host_name)
        .map_err(|message| IpcFailure { message })
}

/// Stops the tunnel of `hostName`. Does nothing if none is running.
#[tauri::command]
#[specta::specta]
pub fn forward_stop(host_name: String, state: State<'_, AppRuntime>) -> Result<(), IpcFailure> {
    state.stop_forward(&host_name);
    Ok(())
}
