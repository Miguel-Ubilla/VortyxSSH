//! Operations of the SFTP file manager.
//!
//! Offers [`FilesWorker`] — a long-lived background task that holds an SSH+SFTP
//! session and handles the [`FilesOrder`] messages the UI thread sends it.
//!
//! None of the operations block the UI.
//! Progress gets reported through [`EngineEvent::FileTransferProgress`].

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use tokio::sync::mpsc;
use tokio::time;

use crate::notices::{EngineEvent, TransferKey};
use crate::ssh::entry::HostEntry;
use crate::ssh::remote::{PasswordPlan, RemoteSession};
use crate::ssh::secrets::SecretAsker;

/// Time allowed for the SFTP channel and subsystem after the login completes.
const OPEN_DEADLINE: Duration = Duration::from_secs(30);

/// Metadata of one file or directory shown in a file panel.
#[derive(Debug, Clone)]
pub struct DirItem {
    /// Bare file name (without the full path).
    pub name: String,
    /// Absolute path as a string (serves as the stable identifier for marked sets).
    pub path: String,
    /// Size of the file in bytes (`0` for directories).
    pub size: u64,
    /// `true` if the entry is a directory.
    pub is_dir: bool,
    /// Time of last modification, as seconds since the Unix epoch, if known.
    pub modified: Option<i64>,
}

impl DirItem {
    /// The artificial `..` entry that points to `parent_link`.
    fn parent_link(parent: &str) -> Self {
        Self {
            name: "..".to_string(),
            path: parent.to_string(),
            size: 0,
            is_dir: true,
            modified: None,
        }
    }
}

/// Commands that the [`FilesWorker`] background task handles.
#[derive(Debug)]
pub enum FilesOrder {
    /// Lists what a remote directory contains.
    ListDir(String),
    /// Downloads a remote file, or a remote folder together with all its contents, to a
    /// local path. A folder that exists is merged into and a file that exists is replaced;
    /// new files and folders receive the permission bits of the source. Within a folder,
    /// symlinks, special files and names this system can't create are skipped; the
    /// transfer continues beyond them and beyond failed files, and the error of its
    /// [`EngineEvent::SftpOpDone`] tallies them. It is stopped by [`FilesWorker::cancel`].
    Download {
        remote: String,
        local: String,
        transfer_id: TransferKey,
    },
    /// Uploads a local file or folder to a remote path, following the rules of `Download`.
    Upload {
        local: String,
        remote: String,
        transfer_id: TransferKey,
    },
    /// Removes a remote file (if that fails, it tries removing an empty directory).
    Delete(String),
    /// Makes a remote directory.
    MkDir(String),
    /// Renames / moves a remote path.
    Rename { from: String, to: String },
    /// Reads the initial 4 096 bytes of a remote file to preview it.
    ReadPreview(String),
    /// Stops the task in an orderly way.
    Disconnect,
}

/// A command paired with the cancel count in force when it was sent (see [`FilesWorker::cancel`]).
type Enqueued = (u64, FilesOrder);

/// Controls a long-lived SSH+SFTP background task.
///
/// Create it with [`FilesWorker::connect`], enqueue commands with
/// [`FilesWorker::send`], and shut down cleanly with [`FilesWorker::disconnect`].
#[derive(Debug)]
pub struct FilesWorker {
    cmd_tx: mpsc::Sender<Enqueued>,
    /// Shared with the task instead of being queued: the transfer that must stop occupies
    /// the queue until it finishes.
    cancels: Arc<AbortFlags>,
}

impl FilesWorker {
    /// Connects to `host` through SSH + the SFTP subsystem and spawns the background task.
    /// If the keys fail to get into a login, the password is requested via `prompter`.
    ///
    /// When it succeeds, [`EngineEvent::SftpConnected`] is sent through `event_tx`.
    /// When it fails, the task sends [`EngineEvent::SftpDisconnected`].
    ///
    /// # Errors
    /// Gives an error if the SSH connection fails before the task is spawned,
    /// a cancelled password prompt among those cases.
    pub async fn attach(
        host: &HostEntry,
        event_tx: mpsc::Sender<EngineEvent>,
        mut prompter: SecretAsker,
    ) -> anyhow::Result<Self> {
        let session = RemoteSession::open_with(host, PasswordPlan::Ask(&mut prompter))
            .await
            .context("SFTP SSH connect")?;
        // Each step of the login has a time limit; the channel must not hang either.
        let sftp = time::timeout(OPEN_DEADLINE, async {
            let stream = session
                .open_files_channel()
                .await
                .context("open SFTP channel")?;
            russh_sftp::client::SftpSession::new(stream)
                .await
                .context("create SFTP session")
        })
        .await
        .map_err(|_| anyhow::anyhow!("SFTP did not start within {}s", OPEN_DEADLINE.as_secs()))??;

        let (cmd_tx, cmd_rx) = mpsc::channel::<Enqueued>(64);
        let cancels = Arc::new(AbortFlags::default());
        let host_name = host.name.clone();

        // This async block owns `session` and `sftp`.  Should the task
        // panic, Rust's unwinding calls their Drop impls before the
        // panic reaches tokio — so the TCP connection is always
        // released, the panic path included.  An explicit catch_unwind is unnecessary.
        let task_cancels = Arc::clone(&cancels);
        tokio::spawn(async move {
            let _ = event_tx
                .send(EngineEvent::FilesLinkUp {
                    host_name: host_name.clone(),
                })
                .await;
            files_worker_loop(session, sftp, cmd_rx, event_tx.clone(), task_cancels).await;
            tracing::info!("SFTP task for '{}' exited", host_name);
        });

        Ok(Self { cmd_tx, cancels })
    }

    /// Queues a command (fire-and-forget). It is dropped silently when the task has exited.
    pub fn enqueue(&self, cmd: FilesOrder) {
        let _ = self.cmd_tx.try_send((self.cancels.count(), cmd));
    }

    /// Cancels all the transfers sent up to now. The running one halts at its following step
    /// and deletes the file it was midway through; files it completed remain. Queued ones
    /// stop before starting. Every one still finishes with its [`EngineEvent::SftpOpDone`],
    /// whose error states that it was cancelled.
    pub fn abort(&self) {
        self.cancels.raise();
    }

    /// Cancels the transfers, then sends [`FilesOrder::Disconnect`] and drops the sender.
    pub fn detach(self) {
        self.enqueue(FilesOrder::Disconnect);
    }
}

impl Drop for FilesWorker {
    // Once its manager is gone, nothing is left that could track a transfer's progress.
    fn drop(&mut self) {
        self.abort();
    }
}

async fn files_worker_loop(
    _ssh: RemoteSession, // held so the SSH connection stays open
    sftp: russh_sftp::client::SftpSession,
    mut cmd_rx: mpsc::Receiver<Enqueued>,
    event_tx: mpsc::Sender<EngineEvent>,
    cancels: Arc<AbortFlags>,
) {
    while let Some((sent, cmd)) = cmd_rx.recv().await {
        let cancel = AbortToken {
            cancels: &cancels,
            sent,
        };
        match cmd {
            FilesOrder::ListDir(path) => match list_remote(&sftp, &path).await {
                Ok(entries) => {
                    let _ = event_tx
                        .send(EngineEvent::RemoteDirListed { path, entries })
                        .await;
                }
                Err(e) => {
                    let _ = event_tx
                        .send(EngineEvent::FilesLinkDown {
                            reason: format!("ListDir failed: {e:#}"),
                        })
                        .await;
                }
            },

            FilesOrder::Download {
                remote,
                local,
                transfer_id,
            } => {
                let result = pull_tree(&sftp, &remote, &local, transfer_id, &event_tx, &cancel)
                    .await
                    .map_err(|e| format!("{e:#}"));
                let _ = event_tx.send(EngineEvent::FileOpFinished { result }).await;
            }

            FilesOrder::Upload {
                local,
                remote,
                transfer_id,
            } => {
                let result = push_tree(&local, &sftp, &remote, transfer_id, &event_tx, &cancel)
                    .await
                    .map_err(|e| format!("{e:#}"));
                let _ = event_tx.send(EngineEvent::FileOpFinished { result }).await;
            }

            FilesOrder::Delete(path) => {
                // remove_file goes first; if it fails, remove_dir is tried (empty dirs only).
                let result = match sftp.remove_file(&path).await {
                    Ok(()) => Ok(()),
                    Err(_) => sftp.remove_dir(&path).await.map_err(|e| e.to_string()),
                };
                let _ = event_tx.send(EngineEvent::FileOpFinished { result }).await;
            }

            FilesOrder::MkDir(path) => {
                let result = sftp.create_dir(&path).await.map_err(|e| e.to_string());
                let _ = event_tx.send(EngineEvent::FileOpFinished { result }).await;
            }

            FilesOrder::Rename { from, to } => {
                let result = sftp.rename(&from, &to).await.map_err(|e| e.to_string());
                let _ = event_tx.send(EngineEvent::FileOpFinished { result }).await;
            }

            FilesOrder::ReadPreview(path) => {
                if let Ok(content) = read_peek(&sftp, &path).await {
                    let _ = event_tx
                        .send(EngineEvent::PeekReady { path, content })
                        .await;
                }
            }

            FilesOrder::Disconnect => break,
        }
    }
}

async fn list_remote(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> anyhow::Result<Vec<DirItem>> {
    let read_dir = sftp
        .read_dir(path)
        .await
        .with_context(|| format!("read remote dir '{path}'"))?;

    let mut entries: Vec<DirItem> = Vec::new();

    // The ".." parent entry (left out at root "/")
    if let Some(parent) = std::path::Path::new(path).parent() {
        let parent_str = parent.to_string_lossy();
        let parent_str = if parent_str.is_empty() {
            "/"
        } else {
            &parent_str
        };
        entries.push(DirItem::parent_link(parent_str));
    }

    for entry in read_dir {
        let name = entry.file_name();
        let ft = entry.file_type();
        let meta = entry.metadata();

        let full_path = remote_child(path, &name);

        entries.push(DirItem {
            name,
            path: full_path,
            size: meta.size.unwrap_or(0),
            is_dir: ft.is_dir(),
            modified: meta.mtime.map(i64::from),
        });
    }

    // Ordering: ".." at the top, followed by dirs, then files — each group alphabetical.
    entries.sort_by(|a, b| {
        if a.name == ".." {
            return std::cmp::Ordering::Less;
        }
        if b.name == ".." {
            return std::cmp::Ordering::Greater;
        }
        match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    });

    Ok(entries)
}

mod control;
mod local;
mod paths;
mod plan;
mod pull;
mod push;
use control::*;
pub use local::{list_local, local_mounts, peek_local};
use paths::*;
use plan::*;
use pull::*;
use push::*;

#[cfg(test)]
mod tests;
