//! Typed IPC events. Each `tauri_specta::Event` gets its wire name from the struct name
//! (`InventoryLoaded` -> "hosts-loaded", `SampleArrived` -> "metrics-updated"), so the
//! frontend consumes them through the generated `events` object.

use serde::{Deserialize, Serialize};

use crate::payloads::{
    DirItemPayload, ForwardStatePayload, FoundServicePayload, HostPayload, HostSamplePayload,
    LinkStatePayload, ProvisionStagePayload, ReleaseNoticePayload, TransferTickPayload,
};

/// Broadcast of the complete host list. `rescan_inventory` emits it once the cache
/// has been refreshed; the bridge does not map `InventoryLoaded`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct InventoryLoaded(pub Vec<HostPayload>);

/// The connection status of a host has changed.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct LinkStateChanged {
    pub host_name: String,
    pub status: LinkStatePayload,
}

/// A new metrics sample for a host.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct SampleArrived {
    pub host_name: String,
    pub metrics: HostSamplePayload,
}

/// Services that the discovery quick-scan detected on a host.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ServicesFound {
    pub host_name: String,
    pub services: Vec<FoundServicePayload>,
}

/// Discovery did not succeed for a host.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ServiceScanFailed {
    pub host_name: String,
    pub message: String,
}

/// The state of a host's port-forwarding tunnel has changed.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ForwardStateChanged {
    pub host_name: String,
    pub status: ForwardStatePayload,
}

/// Outcome of running a snippet on a single host. `run_recipe` emits it directly for
/// each host (one-shot `RemoteSession::run_command`), and not through the shared
/// bridge — the same "the command owns the result" pattern that the SFTP
/// per-session forwarder follows. The core's `Result<String, String>` is
/// flattened into `ok` + `output` (stdout on success, the error message on failure).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct RecipeOutcome {
    pub host_name: String,
    pub snippet_name: String,
    pub ok: bool,
    pub output: String,
}

/// The remote shell of a terminal session exited, or its connection dropped. It
/// carries the **public** registry id (the forwarder maps the core's inner PTY
/// id,). A tab that received output stays open on its last screen, to be closed by
/// the user; one that never did (a failed connect) is torn down. Closes started by
/// the user never emit this.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ShellEnded {
    pub session_id: u64,
    pub had_output: bool,
}

/// An SFTP session has connected. The per-session forwarder adds
/// `sessionId` taken from the channel's owner — the core `FilesLinkUp` carries just
/// the host name.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesConnected {
    pub session_id: u64,
    pub host_name: String,
}

/// A listing of a remote directory finished for one SFTP tab. It is stamped
/// with `sessionId`; the core `RemoteDirListed` carries just the path.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesListed {
    pub session_id: u64,
    pub path: String,
    pub entries: Vec<DirItemPayload>,
}

/// An SFTP op that mutates things (upload/download/mkdir/rename/delete) has finished.
/// The core's `Result<(), String>` is flattened into `ok` + an optional `error`.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesOpFinished {
    pub session_id: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// An SFTP operation reported that it failed. The core emits this when a listing
/// errors, giving a reason for humans; by itself it does not tear the session down.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesDisconnected {
    pub session_id: u64,
    pub reason: String,
}

/// Bytes of a preview for a remote file. It is stamped with `sessionId`; the
/// core `PeekReady` carries just the path + content.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct FilePeek {
    pub session_id: u64,
    pub path: String,
    pub content: String,
}

/// Progress of a transfer, live. The payload is `TransferTickPayload`,
/// which `transfer_owner` routes to the session that owns it.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct TransferTick(pub TransferTickPayload);

/// One progress step of an auto key-setup run. The shared engine bridge maps it
/// from `EngineEvent::KeySetupProgress`; the run is identified by the host name.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionProgressed {
    pub host_name: String,
    pub step: ProvisionStagePayload,
}

/// Key setup is done — key auth has been configured. `keyPath` is the path of the
/// generated private key (a path, never key material,). `passwordOff` is
/// false if the server's password login remained on (no passwordless sudo).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionFinished {
    pub host_name: String,
    pub key_path: String,
    pub password_off: bool,
}

/// Key setup did not succeed. `passwordMayBeOff` is true if Vortyx SSH could
/// not confirm that the server's password login is on: the rollback failed, or the
/// disable step never answered. In other cases password login was left unchanged, or restored.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionFailed {
    pub host_name: String,
    pub error: String,
    pub password_may_be_off: bool,
}

/// Key setup restored the server's sshd config after a late failure.
/// `result` is the failure that set off the rollback.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionRolledBack {
    pub host_name: String,
    pub result: String,
}

/// The startup check found a newer release. The shared engine bridge maps it
/// from `EngineEvent::UpdateAvailable`; it drives the update banner.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAvailable {
    pub info: ReleaseNoticePayload,
}

/// A private key is encrypted, and no passphrase has been cached so far. Frontends
/// prompt once for each key path; the passphrase never travels back out of the backend.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct PassphraseNeeded {
    pub host_name: String,
    pub key_path: String,
}

/// A connection is waiting for the login password of `login` (`user@host`). It is
/// answered with `submit_password`; the password only ever travels inbound. `retry`
/// states that the previous one was refused; `newHostKey` is the fingerprint of a
/// host key seen for the first time on this connection, to be checked before typing.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct PasswordNeeded {
    pub request_id: u64,
    pub host_name: String,
    pub login: String,
    pub retry: bool,
    pub new_host_key: Option<String>,
}

/// An error from the background that is shown to the user.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, tauri_specta::Event)]
pub struct FaultRaised {
    pub message: String,
}
