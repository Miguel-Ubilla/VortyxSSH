//! Traversing a local or remote tree to produce the list of files to transfer.

use std::future::Future;
use std::path::{Path, PathBuf};

use russh_sftp::protocol::{FileAttributes, FileType};

use super::*;

/// Walks the local folder `root`, with permission bits `mode`, and maps it onto
/// the remote folder `dst_root`. Links are never followed: a symlink is skipped, as is
/// anything else that is neither a plain file nor a folder.
pub(super) async fn scan_local_tree(
    root: &str,
    mode: Option<u32>,
    dst_root: &str,
    cancel: &AbortToken<'_>,
    skipped: &mut LeftOut,
) -> anyhow::Result<TreeSchedule> {
    let mut plan = TreeSchedule::default();
    let mut stack = vec![(PathBuf::from(root), dst_root.to_string(), mode, 0)];
    while let Some((src, dst, mode, depth)) = stack.pop() {
        cancel.poll()?;
        // All names along the way are UTF-8, hence the path converts without loss.
        let src_str = src.to_string_lossy().into_owned();
        let mut read_dir = match tokio::fs::read_dir(&src).await {
            Ok(read_dir) => read_dir,
            Err(e) => {
                skipped.record(&src_str, format_args!("read local dir: {e}"));
                continue;
            }
        };
        plan.dirs.push(Scheduled {
            src: src_str.clone(),
            dst: dst.clone(),
            size: 0,
            mode,
        });
        loop {
            let entry = match read_dir.next_entry().await {
                Ok(Some(entry)) => entry,
                Ok(None) => break,
                Err(e) => {
                    skipped.record(&src_str, format_args!("read local dir: {e}"));
                    break;
                }
            };
            let path = entry.path();
            let shown = path.to_string_lossy();
            let Ok(name) = entry.file_name().into_string() else {
                skipped.record(&shown, "name is not valid UTF-8");
                continue;
            };
            // Symlinks are not followed by `DirEntry::metadata`.
            let meta = match entry.metadata().await {
                Ok(meta) => meta,
                Err(e) => {
                    skipped.record(&shown, e);
                    continue;
                }
            };
            let remote = remote_child(&dst, &name);
            let file_type = meta.file_type();
            if file_type.is_dir() && depth < DEPTH_LIMIT {
                stack.push((path.clone(), remote, unix_mode_local(&meta), depth + 1));
            } else if file_type.is_dir() {
                skipped.record(&shown, "nested too deep");
            } else if file_type.is_file() {
                plan.files.push(Scheduled {
                    src: shown.into_owned(),
                    dst: remote,
                    size: meta.len(),
                    mode: unix_mode_local(&meta),
                });
            } else if file_type.is_symlink() {
                skipped.record(&shown, "symbolic link, not followed");
            } else {
                skipped.record(&shown, "not a regular file or folder");
            }
        }
    }
    Ok(plan)
}

/// Traverses the remote folder `root`, with permission bits `mode`, and maps it to
/// the local folder `dst_root`; `list` reads a single remote folder. A symlink is skipped
/// (servers report links, not what they point to), and so is anything that is not a
/// plain file or folder, along with any name that cannot be created here.
pub(super) async fn scan_remote_tree<F, Fut>(
    mut list: F,
    root: &str,
    mode: Option<u32>,
    dst_root: &Path,
    cancel: &AbortToken<'_>,
    skipped: &mut LeftOut,
) -> anyhow::Result<TreeSchedule>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = anyhow::Result<Vec<(String, FileAttributes)>>>,
{
    let mut plan = TreeSchedule::default();
    let mut stack = vec![(root.to_string(), dst_root.to_path_buf(), mode, 0)];
    while let Some((src, dst, mode, depth)) = stack.pop() {
        cancel.poll()?;
        // A server may keep answering a single listing forever.
        let listing = tokio::select! {
            listing = list(src.clone()) => listing,
            () = cancel.is_aborted() => return Err(Aborted.into()),
        };
        let entries = match listing {
            Ok(entries) => entries,
            Err(e) => {
                skipped.record(&src, format_args!("read remote dir: {e:#}"));
                continue;
            }
        };
        plan.dirs.push(Scheduled {
            src: src.clone(),
            dst: dst.to_string_lossy().into_owned(),
            size: 0,
            mode,
        });
        for (name, attrs) in entries {
            let path = remote_child(&src, &name);
            let Some(local) = local_child(&dst, &name) else {
                skipped.record(&path, "name not allowed here");
                continue;
            };
            match attrs.file_type() {
                FileType::Dir if depth < DEPTH_LIMIT => {
                    stack.push((path, local, unix_mode_remote(&attrs), depth + 1));
                }
                FileType::Dir => skipped.record(&path, "nested too deep"),
                FileType::File => plan.files.push(Scheduled {
                    src: path,
                    dst: local.to_string_lossy().into_owned(),
                    size: attrs.size.unwrap_or(0),
                    mode: unix_mode_remote(&attrs),
                }),
                FileType::Symlink => skipped.record(&path, "symbolic link, not followed"),
                FileType::Other => skipped.record(&path, "not a regular file or folder"),
            }
        }
    }
    Ok(plan)
}
