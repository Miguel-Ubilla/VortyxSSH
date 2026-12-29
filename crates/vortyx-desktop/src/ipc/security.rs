//! Startup application password lock commands.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, State};
use vortyx_engine::config::prefs;

use crate::fault::IpcFailure;

/// Tracks whether the desktop UI is currently locked behind the startup password.
#[derive(Debug)]
pub struct AppLockState {
    locked: AtomicBool,
}

impl AppLockState {
    /// Initializes lock state from `config.toml`; falls back to unlocked if unreadable.
    pub fn from_config() -> Self {
        let locked = prefs::is_app_lock_enabled(None).unwrap_or(false);
        Self {
            locked: AtomicBool::new(locked),
        }
    }

    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Acquire)
    }

    pub fn unlock(&self) {
        self.locked.store(false, Ordering::Release);
    }
}

/// Returns `true` while the app is waiting for the startup password.
#[tauri::command]
#[specta::specta]
pub fn app_lock_status(lock: State<'_, AppLockState>) -> Result<bool, IpcFailure> {
    Ok(lock.is_locked())
}

/// Checks `password` against the stored Argon2id hash and unlocks the app when it matches.
#[tauri::command]
#[specta::specta]
pub async fn unlock_app(
    password: String,
    lock: State<'_, AppLockState>,
) -> Result<bool, IpcFailure> {
    let ok =
        tauri::async_runtime::spawn_blocking(move || prefs::verify_stored_app_password(&password))
            .await
            .map_err(|e| IpcFailure {
                message: format!("unlock task failed: {e}"),
            })?
            .map_err(|e| IpcFailure {
                message: e.to_string(),
            })?;
    if ok {
        lock.unlock();
    }
    Ok(ok)
}

/// Exits the application immediately (used from the lock screen).
#[tauri::command]
#[specta::specta]
pub fn quit_app(app: AppHandle) -> Result<(), IpcFailure> {
    app.exit(0);
    Ok(())
}

/// Reads whether the startup password lock is enabled in `config.toml`.
#[tauri::command]
#[specta::specta]
pub async fn read_app_lock_enabled() -> Result<bool, IpcFailure> {
    tauri::async_runtime::spawn_blocking(|| prefs::is_app_lock_enabled(None))
        .await
        .map_err(|e| IpcFailure {
            message: format!("config load task failed: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })
}

/// Enables, updates, or disables the startup password lock.
#[tauri::command]
#[specta::specta]
pub async fn configure_app_lock(
    current_password: Option<String>,
    new_password: Option<String>,
    lock: State<'_, AppLockState>,
) -> Result<bool, IpcFailure> {
    if lock.is_locked() {
        return Err(IpcFailure {
            message: "Unlock the application before changing security settings.".to_string(),
        });
    }
    tauri::async_runtime::spawn_blocking(move || {
        prefs::configure_app_lock(current_password.as_deref(), new_password.as_deref())
    })
    .await
    .map_err(|e| IpcFailure {
        message: format!("security update task failed: {e}"),
    })?
    .map_err(|e| IpcFailure {
        message: e.to_string(),
    })
}
