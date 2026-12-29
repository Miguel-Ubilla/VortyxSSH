//! Unlocks identity files protected by a passphrase and responds to login-password
//! prompts (kept in memory only).

use crate::fault::IpcFailure;

/// Uses `passphrase` to decrypt `key_path` and keeps it for the lifetime of this
/// process. Only a key that the core announced in `key-passphrase-required` is
/// accepted; connections waiting for it try again immediately.
#[tauri::command]
#[specta::specta]
pub async fn submit_passphrase(key_path: String, passphrase: String) -> Result<(), IpcFailure> {
    tauri::async_runtime::spawn_blocking(move || {
        vortyx_engine::ssh::keyring::unlock_key(&key_path, &passphrase)
    })
    .await
    .map_err(|e| IpcFailure {
        message: format!("unlock task failed: {e}"),
    })?
    .map_err(|e| IpcFailure {
        message: e.to_string(),
    })
}

/// Responds to the `password-required` prompt `request_id` with a password to try,
/// or with `null` to abort that login. The connection verifies it against the
/// server and prompts again if the server rejects it.
#[tauri::command]
#[specta::specta]
pub fn submit_password(request_id: u64, password: Option<String>) -> Result<(), IpcFailure> {
    vortyx_engine::ssh::secrets::deliver_answer(request_id, password).map_err(|e| IpcFailure {
        message: e.to_string(),
    })
}
