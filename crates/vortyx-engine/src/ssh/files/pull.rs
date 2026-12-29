//! Transfers going from the remote side to the local one.

use std::path::Path;

use anyhow::Context;
use russh_sftp::protocol::FileType;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use super::*;
use crate::notices::{EngineEvent, TransferKey};

/// Downloads a remote file, or a remote folder recursively, into `local`.
pub(super) async fn pull_tree(
    sftp: &russh_sftp::client::SftpSession,
    remote: &str,
    local: &str,
    transfer_id: TransferKey,
    event_tx: &mpsc::Sender<EngineEvent>,
    cancel: &AbortToken<'_>,
) -> anyhow::Result<()> {
    vet_paths(local, remote)?;
    vet_download_name(remote, local)?;
    cancel.poll()?;

    // Size, mode and type are gathered on a best-effort basis: when stat fails it is downloaded
    // as a file, and the open below explains the reason. With no permissions the type is
    // unknown as well.
    let meta = sftp.metadata(remote).await.ok();
    let mode = meta.as_ref().and_then(unix_mode_remote);
    match meta
        .as_ref()
        .map(|m| (m.permissions.is_some(), m.file_type()))
    {
        Some((_, FileType::Dir)) => {}
        Some((true, FileType::Symlink | FileType::Other)) => {
            anyhow::bail!("'{remote}' is not a regular file or folder")
        }
        _ => {
            let total = meta.and_then(|m| m.size).unwrap_or(0);
            let mut progress = ByteMeter::begin(transfer_id, total, event_tx).await;
            return pull_file(sftp, remote, local, mode, &mut progress, cancel).await;
        }
    }

    let mut skipped = LeftOut::default();
    let list = |dir: String| async move {
        let entries = sftp.read_dir(dir).await?;
        anyhow::Ok(entries.map(|e| (e.file_name(), e.metadata())).collect())
    };
    let plan = scan_remote_tree(list, remote, mode, Path::new(local), cancel, &mut skipped).await?;
    let mut progress = ByteMeter::begin(transfer_id, plan.byte_total(), event_tx).await;
    for dir in &plan.dirs {
        cancel.poll()?;
        if let Err(e) = make_local_dir(&dir.dst, dir.mode).await {
            skipped.record(&dir.src, format_args!("create local dir: {e}"));
        }
    }
    for file in &plan.files {
        match pull_file(sftp, &file.src, &file.dst, file.mode, &mut progress, cancel).await {
            Err(e) if e.is::<Aborted>() => return Err(e),
            Err(e) => skipped.record(&file.src, format_args!("{e:#}")),
            Ok(()) => {}
        }
    }
    skipped.finish()
}

pub(super) async fn pull_file(
    sftp: &russh_sftp::client::SftpSession,
    remote: &str,
    local: &str,
    mode: Option<u32>,
    progress: &mut ByteMeter<'_>,
    cancel: &AbortToken<'_>,
) -> anyhow::Result<()> {
    cancel.poll()?;
    let remote_file = sftp
        .open(remote)
        .await
        .context("open remote file for download")?;
    save_to_disk(remote_file, local, mode, progress, cancel).await
}

/// Writes all that `source` produces into the local file `local`. On a cancel or a failure,
/// the portion written so far is removed, as it could otherwise be mistaken for the full file.
pub(super) async fn save_to_disk(
    mut source: impl AsyncRead + Unpin,
    local: &str,
    mode: Option<u32>,
    progress: &mut ByteMeter<'_>,
    cancel: &AbortToken<'_>,
) -> anyhow::Result<()> {
    // Cancelling during the remote open leaves any file already present untouched.
    cancel.poll()?;
    let mut local_file = open_local_file(local, mode)
        .await
        .context("create local file")?;

    let mut buf = vec![0u8; 65_536];
    let copied = async {
        loop {
            cancel.poll()?;
            // Otherwise a stalled server would delay a cancel until its request times out.
            let n = tokio::select! {
                n = source.read(&mut buf) => n.context("read remote file")?,
                () = cancel.is_aborted() => return Err(Aborted.into()),
            };
            if n == 0 {
                return Ok(());
            }
            local_file
                .write_all(&buf[..n])
                .await
                .context("write local file")?;
            progress.credit(n).await;
        }
    }
    .await;

    // The final write could still be in flight; if it fails, it fails here.
    let flushed = local_file.flush().await.context("write local file");
    let result = copied.and(flushed);
    if result.is_err() {
        drop(local_file);
        let _ = tokio::fs::remove_file(local).await;
    }
    result
}

/// Creates the local file `primary_file`, or truncates it if present. A new file receives the
/// permission bits `mode` minus the umask, the way sftp does it, with owner write added so
/// the next transfer can overwrite it; an existing file retains its own.
pub(super) async fn open_local_file(
    path: &str,
    mode: Option<u32>,
) -> std::io::Result<tokio::fs::File> {
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        options.mode(mode | 0o200);
    }
    #[cfg(not(unix))]
    let _ = mode;
    options.open(path).await
}

/// Creates the local folder `primary_file`, or merges into the existing one. A new folder
/// receives the permission bits `mode` minus the umask, with owner access added so it can
/// be populated.
pub(super) async fn make_local_dir(path: &str, mode: Option<u32>) -> std::io::Result<()> {
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        builder.mode(mode | 0o700);
    }
    #[cfg(not(unix))]
    let _ = mode;
    builder.create(path).await
}

pub(super) async fn read_peek(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> anyhow::Result<String> {
    let mut file = sftp.open(path).await.context("open for preview")?;
    let mut buf = vec![0u8; 4_096];
    let n = file.read(&mut buf).await.context("read preview bytes")?;
    buf.truncate(n);
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
