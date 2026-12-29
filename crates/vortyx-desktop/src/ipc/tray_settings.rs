//! System tray: the preference belongs to the frontend, which passes
//! it on to this place, where the window events it controls are handled.

use tauri::AppHandle;

use crate::fault::IpcFailure;
use crate::payloads::TrayCapabilityPayload;

/// Chooses whether to minimize and close to the tray. Resolves to what this desktop permits —
/// a tray at all, and minimizing into it; for whatever it does not permit, the window carries on
/// as it did before.
#[tauri::command]
#[specta::specta]
pub async fn configure_tray(
    app: AppHandle,
    minimize_to_tray: bool,
    close_to_tray: bool,
) -> Result<TrayCapabilityPayload, IpcFailure> {
    let error = |e: &dyn std::fmt::Display| IpcFailure {
        message: e.to_string(),
    };
    // Other processes provide these answers, so they are queried ahead of the main thread.
    let hosts = tokio::task::spawn_blocking(crate::systray::read_roster)
        .await
        .map_err(|e| error(&e))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    // Building and showing the icon happens on the main thread; a Linux build that panics there
    // would bring the event loop down with it, which is why `install_policy` probes first.
    app.run_on_main_thread(move || {
        let _ = tx.send(crate::systray::install_policy(
            &handle,
            minimize_to_tray,
            close_to_tray,
            hosts,
        ));
    })
    .map_err(|e| error(&e))?;
    rx.await
        .map_err(|e| error(&e))?
        .map_err(|message| IpcFailure { message })
}
