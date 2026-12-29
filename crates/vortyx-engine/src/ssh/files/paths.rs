//! Joining paths, plus the name checks that keep a transfer within its target.

use std::path::{Path, PathBuf};

/// The remote directory `dir` with `name` appended.
pub(super) fn remote_child(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Tells if a name supplied by the server can be created locally exactly as given: a single
/// plain path component, so that it neither escapes the destination nor, like Windows'
/// `C:x`, replaces it.
pub(super) fn is_plain_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    let single = matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(part)), None) if part == name
    );
    single && !name.contains('\0') && (!cfg!(windows) || is_reserved_windows_name(name))
}

/// The rules of Windows itself: no `:` (drives, alternate streams) or any other reserved
/// character, no dot or space at the end (Win32 strips them, so `a.` would overwrite `a`),
/// and no device name, whether or not it has an extension (`aux.c` opens the AUX device).
pub(super) fn is_reserved_windows_name(name: &str) -> bool {
    if name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c)) || name.ends_with(['.', ' ']) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    let device = match upper.get(..3) {
        Some("CON" | "PRN" | "AUX" | "NUL") => upper.len() == 3,
        Some("COM" | "LPT") => {
            let port = &upper[3..];
            port.chars().count() == 1 && "0123456789\u{b9}\u{b2}\u{b3}".contains(port)
        }
        _ => false,
    };
    !device
}

/// The server's `name` appended to the local folder `dir`, except when the result would be
/// something other than a direct child of `dir`.
pub(super) fn local_child(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(name);
    (is_plain_name(name) && path.parent() == Some(dir)).then_some(path)
}

/// Refuses a download whose own name, whether as the server lists it or as `local` ends,
/// could not be created here exactly as it is: the frontends derive `local` from that name,
/// and on Windows `a\b` would become a folder plus a file.
pub(super) fn vet_download_name(remote: &str, local: &str) -> anyhow::Result<()> {
    let local_name = Path::new(local).file_name().and_then(|n| n.to_str());
    for name in [remote.rsplit('/').next(), local_name] {
        let name = name.unwrap_or_default();
        if !is_plain_name(name) {
            anyhow::bail!("'{name}' is not a name that can be created here");
        }
    }
    Ok(())
}

/// Refuses a transfer when its local path escapes upward with `..` or when either path
/// contains a null byte.
pub(super) fn vet_paths(local: &str, remote: &str) -> anyhow::Result<()> {
    if Path::new(local)
        .components()
        .any(|c| c == std::path::Component::ParentDir)
    {
        anyhow::bail!("Local path contains '..': {local}");
    }
    if local.contains('\0') || remote.contains('\0') {
        anyhow::bail!("Path contains null bytes");
    }
    Ok(())
}

/// Depth limit of a folder transfer: beyond any real tree, yet below one that a server
/// invents so that it never ends.
pub(super) const DEPTH_LIMIT: usize = 64;
