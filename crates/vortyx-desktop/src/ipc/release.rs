//! Commands for checking releases and installing them. `probe_release` and the startup
//! check ask GitHub by way of the engine's `releases` module and convert the answer to
//! `ReleaseNoticePayload`; the banner is driven by them. `apply_release` installs the
//! new version using `tauri-plugin-updater` (or the `.deb` on Debian-based systems).
//! Update prefs make a round trip through the `[update]` section of the shared config.

use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::mpsc;

use vortyx_engine::config::prefs::{
    read_preferences, store_update_prefs as core_save_update_config,
};
use vortyx_engine::notices::EngineEvent;
use vortyx_engine::releases;

use crate::fault::IpcFailure;
use crate::payloads::{ReleaseNoticePayload, UpdatePrefsPayload};

/// Ask GitHub whether a newer release exists. `None` means nothing newer — the
/// core swallows network/parse errors, so a failed check never causes disruption.
#[tauri::command]
#[specta::specta]
pub async fn probe_release() -> Result<Option<ReleaseNoticePayload>, IpcFailure> {
    Ok(releases::look_for_newer()
        .await
        .as_ref()
        .map(ReleaseNoticePayload::from))
}

/// Fetch and install the newest desktop bundle through `tauri-plugin-updater`.
/// If the updater is not configured for this platform, it reports "not available
/// yet" instead of touching the binary that is running.
#[tauri::command]
#[specta::specta]
pub async fn apply_release(app: AppHandle) -> Result<(), IpcFailure> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_none() {
        return install_deb_release(&app).await;
    }

    let updater = app.updater().map_err(|e| IpcFailure {
        message: format!("Self-update is not available yet: {e}"),
    })?;
    match updater.check().await {
        Ok(Some(update)) => {
            update
                .download_and_install(|_, _| {}, || {})
                .await
                .map_err(|e| IpcFailure {
                    message: format!("Update failed: {e}"),
                })?;
            app.restart();
        }
        Ok(None) => Err(IpcFailure {
            message: "No update is currently available to install.".to_string(),
        }),
        Err(e) => Err(IpcFailure {
            message: format!("Self-update is not available yet: {e}"),
        }),
    }
}

#[cfg(target_os = "linux")]
async fn install_deb_release(app: &AppHandle) -> Result<(), IpcFailure> {
    let Some(info) = releases::look_for_newer().await else {
        return Err(IpcFailure {
            message: "No update is currently available to install.".to_string(),
        });
    };
    let deb_path = std::env::temp_dir().join(format!("vortyx-desktop-{}.deb", info.latest));
    releases::fetch_checked_asset(&info.tag, "vortyx-desktop-x86_64.deb", &deb_path)
        .await
        .map_err(|e| IpcFailure {
            message: format!("Download failed: {e}"),
        })?;

    let output = tokio::process::Command::new("pkexec")
        .args(["apt-get", "install", "-y", "--reinstall"])
        .arg(&deb_path)
        .output()
        .await
        .map_err(|e| {
            let _ = std::fs::remove_file(&deb_path);
            IpcFailure {
                message: format!("Failed to launch pkexec installer: {e}"),
            }
        })?;
    let _ = std::fs::remove_file(&deb_path);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = if stderr.trim().is_empty() {
            "Installation was cancelled or failed.".to_string()
        } else {
            format!("Installation failed: {}", stderr.trim())
        };
        return Err(IpcFailure { message: msg });
    }

    app.restart();
}

/// Load the update-checker preferences out of the shared config.
#[tauri::command]
#[specta::specta]
pub async fn read_update_prefs() -> Result<UpdatePrefsPayload, IpcFailure> {
    let config = tauri::async_runtime::spawn_blocking(|| read_preferences(None))
        .await
        .map_err(|e| IpcFailure {
            message: format!("config load task failed: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })?;
    Ok((&config.update).into())
}

/// Save the update-checker preferences into the `[update]` section of the shared config. The write happens away from the async worker — parse + atomic write are blocking.
#[tauri::command]
#[specta::specta]
pub async fn write_update_prefs(config: UpdatePrefsPayload) -> Result<(), IpcFailure> {
    let update = config.into();
    tauri::async_runtime::spawn_blocking(move || core_save_update_config(&update))
        .await
        .map_err(|e| IpcFailure {
            message: format!("config save task failed: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })
}

/// The update check at startup (/): respect `check_on_startup` and the
/// version the user skipped, then emit `ReleaseFound` on the shared engine channel (the
/// bridge turns it into `update-available`). Errors are swallowed — a failed check never
/// interrupts startup.
pub async fn boot_release_probe(engine_tx: mpsc::Sender<EngineEvent>) {
    let config = read_preferences(None).unwrap_or_default().update;
    if !config.check_on_startup {
        return;
    }
    if let Some(info) = releases::look_for_newer().await
        && info.latest != config.skip_version
    {
        let _ = engine_tx.send(EngineEvent::ReleaseFound(info)).await;
    }
}
