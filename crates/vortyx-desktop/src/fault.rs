//! Error for commands, passed over the IPC boundary. Commands return
//! `Result<T, CommandError>`, and the frontend shows `message`.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct IpcFailure {
    pub message: String,
}
