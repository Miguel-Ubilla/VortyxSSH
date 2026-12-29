//! Transfers from local to remote.

use std::time::Duration;

use anyhow::Context;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time;

use super::*;
use crate::notices::{EngineEvent, TransferKey};

/// Uploads to `remote` a local file or, recursively, a local folder.
pub(super) async fn push_tree(
    local: &str,
    sftp: &russh_sftp::client::SftpSession,
    remote: &str,
    transfer_id: TransferKey,
    event_tx: &mpsc::Sender<EngineEvent>,
    cancel: &AbortToken<'_>,
) -> anyhow::Result<()> {
    vet_paths(local, remote)?;
    cancel.poll()?;

    // A symlink is followed: if the user picked a linked folder, it goes up as a folder.
    let meta = tokio::fs::metadata(local)
        .await
        .context("open local file for upload")?;
    let mode = unix_mode_local(&meta);
    if meta.is_file() {
        let mut progress = ByteMeter::begin(transfer_id, meta.len(), event_tx).await;
        return push_file(local, sftp, remote, mode, &mut progress, cancel).await;
    }
    if !meta.is_dir() {
        anyhow::bail!("'{local}' is not a regular file or folder");
    }

    let mut skipped = LeftOut::default();
    let plan = scan_local_tree(local, mode, remote, cancel, &mut skipped).await?;
    let mut progress = ByteMeter::begin(transfer_id, plan.byte_total(), event_tx).await;
    for dir in &plan.dirs {
        cancel.poll()?;
        if let Err(e) = make_remote_dir(sftp, &dir.dst, dir.mode).await {
            skipped.record(&dir.src, format_args!("{e:#}"));
        }
    }
    for file in &plan.files {
        match push_file(&file.src, sftp, &file.dst, file.mode, &mut progress, cancel).await {
            Err(e) if e.is::<Aborted>() => return Err(e),
            Err(e) => skipped.record(&file.src, format_args!("{e:#}")),
            Ok(()) => {}
        }
    }
    skipped.finish()
}

/// Makes the remote folder `primary_file`, or merges into the one already there. A new
/// folder receives the permission bits `mode`, with owner access added so it can be filled.
pub(super) async fn make_remote_dir(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
    mode: Option<u32>,
) -> anyhow::Result<()> {
    if let Err(e) = sftp.create_dir(path).await {
        if sftp
            .metadata(path)
            .await
            .is_ok_and(|m| m.file_type().is_dir())
        {
            return Ok(());
        }
        return Err(e).context("create remote dir");
    }
    // SFTP's mkdir accepts a mode, yet this client does not send any. A server may
    // refuse to apply one; the folder exists regardless.
    if let Some(mode) = mode {
        let attrs = FileAttributes {
            permissions: Some(mode | 0o700),
            ..FileAttributes::empty()
        };
        let _ = sftp.set_metadata(path, attrs).await;
    }
    Ok(())
}

pub(super) async fn push_file(
    local: &str,
    sftp: &russh_sftp::client::SftpSession,
    remote: &str,
    mode: Option<u32>,
    progress: &mut ByteMeter<'_>,
    cancel: &AbortToken<'_>,
) -> anyhow::Result<()> {
    cancel.poll()?;
    let mut local_file = tokio::fs::File::open(local)
        .await
        .context("open local file for upload")?;
    // A new file receives the source's mode minus the server's umask, with owner write
    // added so the next upload can replace it; an existing file keeps its own mode.
    let attrs = FileAttributes {
        permissions: mode.map(|mode| mode | 0o200),
        ..FileAttributes::empty()
    };
    let flags = OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE;
    let mut remote_file = sftp
        .open_with_flags_and_attributes(remote, flags, attrs)
        .await
        .context("create remote file for upload")?;

    let mut buf = vec![0u8; 65_536];
    let copied = async {
        loop {
            cancel.poll()?;
            let n = local_file.read(&mut buf).await.context("read local file")?;
            if n == 0 {
                // Flush pending writes and wait for SSH_FXP_CLOSE so the remote file is
                // complete and closed before returning.
                tokio::select! {
                    closed = remote_file.shutdown() => {
                        closed.context("close remote file")?;
                    }
                    () = cancel.is_aborted() => return Err(Aborted.into()),
                }
                return Ok(());
            }
            // Otherwise a stalled server would keep a cancel waiting until its request times out.
            tokio::select! {
                written = remote_file.write_all(&buf[..n]) => {
                    written.context("write remote file")?;
                }
                () = cancel.is_aborted() => return Err(Aborted.into()),
            }
            progress.credit(n).await;
        }
    }
    .await;

    if copied.is_err() {
        // Time-limited: a server that stalled the copy might not respond to these either.
        let _ = time::timeout(Duration::from_secs(5), async {
            // Closing comes first; otherwise the handle would only close after the removal.
            let _ = remote_file.shutdown().await;
            let _ = sftp.remove_file(remote).await;
        })
        .await;
    }
    copied
}
