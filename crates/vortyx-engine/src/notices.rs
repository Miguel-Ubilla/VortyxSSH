//! Domain events, together with the types of their payloads.
//!
//! Background tasks (the metrics poller, SFTP, PTY sessions, discovery and the
//! update checker) tell the frontend what happened by sending [`EngineEvent`]
//! values over an `mpsc` channel. Frontends wrap these in their own event
//! type, alongside the input events.

use std::time::Instant;

use crate::config::recipes::Recipe;
use crate::ssh::entry::{HostEntry, LinkState};
use crate::ssh::files::DirItem;
use crate::ssh::forwarding::ForwardState;
use crate::ssh::provision::ProvisionStage;

/// Type aliases acting as placeholders for later stages.
/// `HostId` is the `name` field of the host — a stable key that people can read.
pub type HostKey = String;
pub type SessionId = u64;
pub type TransferKey = u64;

/// One process row for the "top processes" panel.
#[derive(Debug, Clone)]
pub struct TopProcess {
    /// Name of the process / command.
    pub name: String,
    /// CPU usage, as a percentage.
    pub cpu_percent: f64,
    /// Memory usage, as a percentage.
    pub mem_percent: f64,
}

/// Current metrics gathered from a remote server.
#[derive(Debug, Clone)]
pub struct HostSample {
    pub cpu_percent: Option<f64>,
    pub ram_percent: Option<f64>,
    pub disk_percent: Option<f64>,
    pub uptime: Option<String>,
    pub load_avg: Option<String>,
    /// Information about the OS (e.g., "Ubuntu 22.04 LTS", "Debian GNU/Linux 11").
    pub os_info: Option<String>,
    /// Processes with the highest CPU usage (3 at most).
    pub top_processes: Option<Vec<TopProcess>>,
    /// Moment at which these metrics were last collected successfully.
    pub last_updated: Instant,
}

impl Default for HostSample {
    fn default() -> Self {
        Self {
            cpu_percent: None,
            ram_percent: None,
            disk_percent: None,
            uptime: None,
            load_avg: None,
            os_info: None,
            top_processes: None,
            last_updated: Instant::now(),
        }
    }
}

/// Domain events emitted by the SSH engine, the config loaders and the update
/// checker. Background tasks deliver them through a dedicated channel; the
/// frontend wraps them in its own event stream.
#[derive(Debug)]
pub enum EngineEvent {
    /// SSH metrics that a background task has received.
    MetricsSampled(HostKey, HostSample),
    /// The connection status of a host changed (reported by the metrics poller).
    LinkStateChanged(HostKey, LinkState),
    /// Progress of a file transfer: (transfer_id, bytes_done, bytes_total).
    TransferAdvanced(TransferKey, u64, u64),
    /// An error message to be shown to the user.
    Fault(String),
    /// A background task finished loading the host list from disk / SSH config.
    InventoryLoaded(Vec<HostEntry>),
    /// A background task finished loading the snippet list from disk.
    LibraryLoaded(Vec<Recipe>),
    /// Outcome of running a snippet or quick-execute command on a single host.
    /// `output` holds `Ok(stdout)` or `Err(error_message)`.
    RecipeOutcome {
        host_name: String,
        snippet_name: String,
        output: Result<String, String>,
    },

    // -----------------------------------------------------------------------
    // Events of the File Manager
    // -----------------------------------------------------------------------
    /// The remote directory listing has finished.
    RemoteDirListed { path: String, entries: Vec<DirItem> },
    /// The local directory listing has finished.
    LocalFolderListed { path: String, entries: Vec<DirItem> },
    /// The SFTP session was established successfully.
    FilesLinkUp { host_name: String },
    /// SFTP manager is ready and has a connection (it carries the SftpManager handle).
    FilesWorkerReady {
        host_name: String,
        manager: Box<crate::ssh::files::FilesWorker>,
    },
    /// The SFTP session was closed or failed.
    FilesLinkDown { reason: String },
    /// Bytes for previewing a file are available.
    PeekReady { path: String, content: String },
    /// An SFTP operation that modifies state (delete, mkdir, rename, upload, download) ended.
    FileOpFinished { result: Result<(), String> },

    // -----------------------------------------------------------------------
    // Events of the multi-session PTY terminal
    // -----------------------------------------------------------------------
    /// Output came out of a PTY session. Its bytes have already been parsed into the
    /// session's `Arc<Mutex<vt100::Parser>>`; this event is just a light
    /// render nudge, which lets the main loop refresh the `has_activity` state without
    /// pushing bulk output data through the channel.
    ShellOutput(SessionId),
    /// The child process of the PTY ended (the reader thread hit EOF or an I/O error).
    ShellClosed(SessionId),

    // -----------------------------------------------------------------------
    // Smart Server Context — events from discovery
    // -----------------------------------------------------------------------
    /// The quick scan of a host finished, and services were detected.
    ServiceScanDone(HostKey, Vec<FoundService>),
    /// Discovery on a host failed, with an error message.
    ServiceScanFailed(HostKey, String),

    // -----------------------------------------------------------------------
    // Forwarding of ports
    // -----------------------------------------------------------------------
    /// The tunnel of a host changed state.
    ForwardStateChanged(HostKey, ForwardState),

    // -----------------------------------------------------------------------
    // Events of the Auto SSH Key Setup
    // -----------------------------------------------------------------------
    /// Progress report from the key setup (host_id, current step, total steps).
    ProvisionProgress(HostKey, ProvisionStage),
    /// The key setup finished successfully (host_id, private_key_path).
    ProvisionDone(HostKey, std::path::PathBuf),
    /// The key setup ended with an error (host_id, error_message).
    ProvisionFailed(HostKey, String),
    /// An emergency rollback was started (host_id, rollback_result).
    ProvisionRolledBack(HostKey, String),
    /// Login with the key works, yet password login remained enabled: altering the
    /// server's settings requires sudo without a password (host_id, private_key_path).
    ProvisionPartial(HostKey, std::path::PathBuf),
    /// The key setup failed and password login on the server may be disabled: the
    /// rollback failed, or the disable step never replied (host_id, error_message).
    ProvisionFailedUnsafe(HostKey, String),

    /// A private key is encrypted, and no passphrase has been cached for it so far.
    /// Frontends ask once per key path and then call [`crate::ssh::keyring::unlock`].
    PassphraseNeeded {
        host_name: HostKey,
        key_path: String,
    },
    /// A connection to `host_name` is waiting for the login password of `login`
    /// (`user@host`). Frontends reply with [`crate::ssh::secrets::answer`];
    /// `retry` indicates that the previous one was rejected, and `new_host_key` is the
    /// fingerprint of a host key seen for the first time on this connection.
    SecretNeeded {
        request_id: u64,
        host_name: HostKey,
        login: String,
        retry: bool,
        new_host_key: Option<String>,
    },

    // -----------------------------------------------------------------------
    // Events of the update checker
    // -----------------------------------------------------------------------
    /// At startup, a newer release turned up on GitHub.
    ReleaseFound(crate::releases::ReleaseNotice),
    /// A self-update ended — `Ok` if it worked, `Err` carrying a message if it failed.
    ReleaseApplied(Result<(), String>),
}

// ---------------------------------------------------------------------------
// Smart Server Context — data structures
// ---------------------------------------------------------------------------

/// Represents a service that was detected on a remote server.
#[derive(Debug, Clone)]
pub struct FoundService {
    pub kind: DetectedKind,
    pub metrics: Vec<ServiceStat>,
}

/// Kind of service detected on the server.
/// Just 5 core services are supported: Docker, Nginx, PostgreSQL, Redis, Node.js.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DetectedKind {
    Docker,
    Nginx,
    PostgreSQL,
    Redis,
    NodeJS,
}

/// A metric gathered from one particular service.
#[derive(Debug, Clone)]
pub struct ServiceStat {
    pub name: String,   // for instance, "containers_running"
    pub value: Reading, // Value with a type
}

/// Metric value with a type.
#[derive(Debug, Clone)]
pub enum Reading {
    Integer(i64),
}
