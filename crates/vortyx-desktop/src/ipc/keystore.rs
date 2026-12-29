//! CRUD for managed SSH keys, stored in `~/.config/vortyx-desktop/keys/` and `keys.toml`.

use vortyx_engine::config::keystore::{erase_key, read_keystore, store_key};

use crate::fault::IpcFailure;
use crate::payloads::StoredKeyPayload;

#[tauri::command]
#[specta::specta]
pub async fn list_stored_keys() -> Result<Vec<StoredKeyPayload>, IpcFailure> {
    let keys = tokio::task::spawn_blocking(read_keystore)
        .await
        .map_err(|e| IpcFailure {
            message: format!("task panicked: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })?;
    Ok(keys.iter().map(StoredKeyPayload::from).collect())
}

#[tauri::command]
#[specta::specta]
pub async fn import_key(name: String, private_key: String) -> Result<StoredKeyPayload, IpcFailure> {
    let entry = tokio::task::spawn_blocking(move || store_key(&name, &private_key))
        .await
        .map_err(|e| IpcFailure {
            message: format!("task panicked: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })?;
    Ok(StoredKeyPayload::from(&entry))
}

#[tauri::command]
#[specta::specta]
pub async fn discard_key(id: String) -> Result<(), IpcFailure> {
    tokio::task::spawn_blocking(move || erase_key(&id))
        .await
        .map_err(|e| IpcFailure {
            message: format!("task panicked: {e}"),
        })?
        .map_err(|e| IpcFailure {
            message: e.to_string(),
        })?;
    Ok(())
}
