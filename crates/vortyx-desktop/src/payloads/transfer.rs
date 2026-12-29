//! Listings of remote files, transfer ticks, and raw shell output.

use serde::{Deserialize, Serialize};

use vortyx_engine::ssh::files::DirItem;

/// An entry (file or directory) in an SFTP panel listing. Derived from the
/// core `DirItem`; `primary_file` is the absolute path that the frontend marks entries by.
/// `modified` is expressed in Unix seconds, `null` when unknown.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DirItemPayload {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub is_dir: bool,
    pub modified: Option<i64>,
}

/// Real-time progress of a single SFTP upload/download. The GUI allocates
/// `transferId` when it starts the transfer and resolves the owning `sessionId` through
/// `transfer_owner`; `done`/`byte_total` are byte counts (`byte_total` is `0` if the
/// remote size is unknown).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TransferTickPayload {
    pub session_id: u64,
    pub transfer_id: u64,
    pub done: u64,
    pub total: u64,
}

/// Unprocessed PTY output bytes for the per-session `Channel` of a terminal session (
///). Intentionally **not** `Serialize`: this avoids the blanket
/// `Serialize -> IpcResponse` mapping (which would JSON-encode into a slow `number[]`),
/// so the bytes travel over the channel as a raw `ArrayBuffer` that xterm writes directly.
/// It is only ever sent, never received — the only non-payload on the boundary.
#[derive(specta::Type)]
#[specta(transparent)]
pub struct ShellChunk(pub Vec<u8>);

impl tauri::ipc::IpcResponse for ShellChunk {
    fn body(self) -> tauri::Result<tauri::ipc::InvokeResponseBody> {
        Ok(tauri::ipc::InvokeResponseBody::Raw(self.0))
    }
}

impl From<&DirItem> for DirItemPayload {
    fn from(entry: &DirItem) -> Self {
        Self {
            name: entry.name.clone(),
            path: entry.path.clone(),
            size: entry.size,
            is_dir: entry.is_dir,
            modified: entry.modified,
        }
    }
}
