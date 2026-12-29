//! Cancellation flags, byte counting and the plan for a tree transfer.

use std::sync::atomic::{AtomicU64, Ordering};

use russh_sftp::protocol::FileAttributes;
use tokio::sync::{Notify, mpsc};

use crate::notices::{EngineEvent, TransferKey};

/// Count of cancellations of a manager's transfers, plus a wake-up for any step that
/// is waiting on it.
#[derive(Debug, Default)]
pub(super) struct AbortFlags {
    pub(super) tally: AtomicU64,
    pub(super) changed: Notify,
}

impl AbortFlags {
    pub(super) fn count(&self) -> u64 {
        self.tally.load(Ordering::Relaxed)
    }

    pub(super) fn raise(&self) {
        self.tally.fetch_add(1, Ordering::Relaxed);
        self.changed.notify_waiters();
    }
}

/// Tells whether the current transfer was cancelled: the manager's cancel count is
/// no longer the one that was current when its command was sent.
pub(super) struct AbortToken<'a> {
    pub(super) cancels: &'a AbortFlags,
    pub(super) sent: u64,
}

impl AbortToken<'_> {
    pub(super) fn poll(&self) -> anyhow::Result<()> {
        if self.cancels.count() == self.sent {
            Ok(())
        } else {
            Err(Aborted.into())
        }
    }

    /// Completes when the transfer gets cancelled, meant for a step the server may keep running.
    pub(super) async fn is_aborted(&self) {
        loop {
            // Created ahead of the check, so a cancel landing in between still wakes it.
            let changed = self.cancels.changed.notified();
            if self.poll().is_err() {
                return;
            }
            changed.await;
        }
    }
}

/// Error with which a cancelled transfer finishes.
#[derive(Debug, thiserror::Error)]
#[error("Transfer cancelled")]
pub(super) struct Aborted;

/// Whatever a folder transfer did not include. It continues after each skip and
/// failure, and reports all of them in its single result.
#[derive(Debug, Default)]
pub(super) struct LeftOut {
    pub(super) count: usize,
    pub(super) first: Option<String>,
}

impl LeftOut {
    pub(super) fn record(&mut self, path: &str, reason: impl std::fmt::Display) {
        self.count += 1;
        self.first
            .get_or_insert_with(|| format!("'{path}': {reason}"));
    }

    pub(super) fn finish(self) -> anyhow::Result<()> {
        let Some(first) = self.first else {
            return Ok(());
        };
        let items = if self.count == 1 { "item" } else { "items" };
        anyhow::bail!("{} {items} skipped or failed, first {first}", self.count)
    }
}

/// A single folder or file belonging to a folder transfer.
#[derive(Debug, PartialEq)]
pub(super) struct Scheduled {
    pub(super) src: String,
    pub(super) dst: String,
    pub(super) size: u64,
    /// Permission bits of the source, if they are known.
    pub(super) mode: Option<u32>,
}

/// All that a folder transfer creates, computed before any byte is moved so the
/// progress bar spans the entire folder. `dirs` puts parents ahead of children.
#[derive(Debug, Default)]
pub(super) struct TreeSchedule {
    pub(super) dirs: Vec<Scheduled>,
    pub(super) files: Vec<Scheduled>,
}

impl TreeSchedule {
    /// Sizes are provided by the server, which could claim any value.
    pub(super) fn byte_total(&self) -> u64 {
        self.files
            .iter()
            .fold(0, |total, f| total.saturating_add(f.size))
    }
}

/// Progress in bytes over all the files of a single transfer.
pub(super) struct ByteMeter<'a> {
    pub(super) transfer_id: TransferKey,
    pub(super) done: u64,
    pub(super) total: u64,
    pub(super) event_tx: &'a mpsc::Sender<EngineEvent>,
}

impl<'a> ByteMeter<'a> {
    /// Begins counting. The frontends learn from its first tick that planning has ended.
    pub(super) async fn begin(
        transfer_id: TransferKey,
        total: u64,
        event_tx: &'a mpsc::Sender<EngineEvent>,
    ) -> Self {
        let mut progress = Self {
            transfer_id,
            done: 0,
            total,
            event_tx,
        };
        progress.credit(0).await;
        progress
    }

    pub(super) async fn credit(&mut self, n: usize) {
        self.done += n as u64;
        let _ = self
            .event_tx
            .send(EngineEvent::TransferAdvanced(
                self.transfer_id,
                self.done,
                self.total,
            ))
            .await;
    }
}

/// Permission bits of a local file; Windows has none to provide.
pub(super) fn unix_mode_local(meta: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Permission bits of a remote entry, if the server sent them.
pub(super) fn unix_mode_remote(attrs: &FileAttributes) -> Option<u32> {
    attrs.permissions.map(|p| p & 0o777)
}
