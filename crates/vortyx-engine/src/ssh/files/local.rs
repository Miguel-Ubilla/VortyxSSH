//! Helpers for the local filesystem: listing, mounts and previews.

use anyhow::Context;
use tokio::io::AsyncReadExt;

use super::*;

/// Seconds elapsed since the Unix epoch for a file time, or `None` when it is not available.
pub(super) fn epoch_seconds(time: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    let time = time.ok()?;
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).ok(),
        Err(e) => i64::try_from(e.duration().as_secs()).ok().map(|s| -s),
    }
}

/// Lists the entries in a local directory, sorted with directories first and then alphabetically.
///
/// A `".."` entry for the parent directory is put in front (left out at the filesystem root).
///
/// # Errors
/// An error is returned when the directory cannot be read (e.g. permission denied).
pub async fn list_local(path: &str) -> anyhow::Result<Vec<DirItem>> {
    let mut read_dir = tokio::fs::read_dir(path)
        .await
        .with_context(|| format!("read local dir '{path}'"))?;

    let mut entries: Vec<DirItem> = Vec::new();

    // Parent entry "..".
    if let Some(parent) = std::path::Path::new(path).parent() {
        let parent_str = parent.to_string_lossy();
        let parent_str = if parent_str.is_empty() {
            "/"
        } else {
            &parent_str
        };
        entries.push(DirItem::parent_link(parent_str));
    }

    while let Some(entry) = read_dir
        .next_entry()
        .await
        .context("read local dir entry")?
    {
        let file_type = entry.file_type().await.ok();
        let is_dir = file_type.as_ref().map(|ft| ft.is_dir()).unwrap_or(false);
        let meta = entry.metadata().await.ok();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);

        let name = entry.file_name().to_string_lossy().into_owned();
        let path_str = entry.path().to_string_lossy().into_owned();

        entries.push(DirItem {
            name,
            path: path_str,
            size,
            is_dir,
            modified: meta.and_then(|m| epoch_seconds(m.modified())),
        });
    }

    // Ordering: ".." first, then dirs, then files — alphabetical and case-insensitive.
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

/// Roots from which the local file system can be browsed: each drive letter on
/// Windows, where `..` halts at the drive the pane is on, and `/` on other systems.
pub fn local_mounts() -> Vec<String> {
    #[cfg(windows)]
    {
        // SAFETY: GetLogicalDrives needs no arguments and merely returns a bitmask.
        let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
        drive_letters(mask)
    }
    #[cfg(not(windows))]
    {
        vec!["/".to_string()]
    }
}

/// Roots in the `C:\` style for the drives that are set in `mask` (bit 0 is `A:`).
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn drive_letters(mask: u32) -> Vec<String> {
    (b'A'..=b'Z')
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .map(|(_, letter)| format!("{}:\\", letter as char))
        .collect()
}

/// Reads at most 4 096 bytes of a local file and gives them back as a UTF-8 string.
///
/// Bytes that are not UTF-8 get replaced with the Unicode replacement character.
///
/// # Errors
/// An error is returned when the file cannot be opened or read.
pub async fn peek_local(path: &str) -> anyhow::Result<String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .context("open local file for preview")?;
    let mut buf = vec![0u8; 4_096];
    let n = file
        .read(&mut buf)
        .await
        .context("read local preview bytes")?;
    buf.truncate(n);
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
