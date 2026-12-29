//! Export and import of the whole configuration as one JSON file, optionally sealed with a
//! password. The native file dialogs are opened from here, so the frontend never needs the
//! dialog plugin's own commands.

use std::path::PathBuf;

use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use vortyx_engine::backup;

use crate::fault::IpcFailure;
use crate::payloads::{BackupPreviewPayload, BackupReportPayload};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn failure(e: impl std::fmt::Display) -> IpcFailure {
    IpcFailure {
        message: e.to_string(),
    }
}

/// Runs blocking work (dialogs, disk, Argon2) away from the async workers.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, IpcFailure> + Send + 'static,
) -> Result<T, IpcFailure> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(failure)?
}

/// A password that is empty counts as none.
fn non_empty(password: Option<String>) -> Option<String> {
    password.filter(|p| !p.is_empty())
}

/// Asks where to save, then writes the backup there. With a password the file is sealed
/// and carries passwords and private keys; without one it is readable and carries neither.
/// `ui` is the interface preferences as JSON text. Resolves to the saved path, or `None`
/// when the dialog was dismissed.
#[tauri::command]
#[specta::specta]
pub async fn backup_export(
    app: AppHandle,
    password: Option<String>,
    ui: Option<String>,
) -> Result<Option<String>, IpcFailure> {
    let password = non_empty(password);
    // Fail on a short password before the user has gone through the dialog.
    if let Some(p) = &password
        && p.chars().count() < backup::MIN_PASSWORD_CHARS
    {
        return Err(failure(backup::BackupError::WeakPassword));
    }
    let ui = match ui {
        Some(text) => Some(serde_json::from_str(&text).map_err(failure)?),
        None => None,
    };
    blocking(move || {
        let now = chrono::Utc::now();
        let Some(chosen) = app
            .dialog()
            .file()
            .set_title("Vortyx SSH backup")
            .add_filter("Vortyx SSH backup", &["json"])
            .set_file_name(format!("vortyx-backup-{}.json", now.format("%Y-%m-%d")))
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let path: PathBuf = chosen.into_path().map_err(failure)?;
        let data = backup::collect(password.is_some(), ui).map_err(failure)?;
        let text = backup::seal(&data, password.as_deref(), APP_VERSION, &now.to_rfc3339())
            .map_err(failure)?;
        backup::write_file(&path, &text).map_err(failure)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
}

/// Asks which backup file to import. Resolves to its path, or `None` when dismissed.
#[tauri::command]
#[specta::specta]
pub async fn backup_choose(app: AppHandle) -> Result<Option<String>, IpcFailure> {
    blocking(move || {
        let Some(chosen) = app
            .dialog()
            .file()
            .set_title("Vortyx SSH backup")
            .add_filter("Vortyx SSH backup", &["json"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path: PathBuf = chosen.into_path().map_err(failure)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
}

/// Reads the file and reports what it holds and which version wrote it. A protected file
/// still reports its version before a password is given.
#[tauri::command]
#[specta::specta]
pub async fn backup_inspect(
    path: String,
    password: Option<String>,
) -> Result<BackupPreviewPayload, IpcFailure> {
    let password = non_empty(password);
    blocking(move || {
        let text = backup::read_file(&PathBuf::from(path)).map_err(failure)?;
        backup::preview(&text, password.as_deref(), APP_VERSION)
            .map(BackupPreviewPayload::from)
            .map_err(failure)
    })
    .await
}

/// Merges the backup into this machine's configuration: entries with the same name are
/// replaced, everything else is left alone.
#[tauri::command]
#[specta::specta]
pub async fn backup_import(
    path: String,
    password: Option<String>,
) -> Result<BackupReportPayload, IpcFailure> {
    let password = non_empty(password);
    blocking(move || {
        let text = backup::read_file(&PathBuf::from(path)).map_err(failure)?;
        let (_, data) = backup::open(&text, password.as_deref()).map_err(failure)?;
        backup::apply(data)
            .map(BackupReportPayload::from)
            .map_err(failure)
    })
    .await
}
